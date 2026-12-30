//! Sketch rules: the inline entity record, handle objects,
//! `sgSketch`, its tail and the objects a sketch refers to.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

fn off(base: usize, delta: usize) -> Option<usize> {
    base.checked_add(delta)
}

fn at_off(base: usize, delta: usize, what: &str) -> Res<usize> {
    base.checked_add(delta).ok_or_else(|| bad(what))
}

fn sub(base: usize, delta: usize) -> Option<usize> {
    base.checked_sub(delta)
}

fn sub_at(base: usize, delta: usize, what: &str) -> Res<usize> {
    base.checked_sub(delta).ok_or_else(|| bad(what))
}

/// The bytes of the f64 `-1` a curve record holds after its endpoint indices.
const F64_MINUS_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf];

const RECORD_OBJECT_AT: usize = 35;

const POINT_COORDINATE_MASKS: [u16; 3] = [0x001e, 0x001f, 0x000e];

/// Whether the record at the reader's position, an attribute record that holds an object pointer
/// at +35, is a point record projected from outside the sketch that stands among the curve
/// records: a coordinate mask follows the head where a curve holds its endpoint indices, and the
/// f64 `-1` of a curve is absent. The read position is unchanged.
fn listed_point_follows(r: &mut Reader<'_>) -> Res<bool> {
    let at = at_off(r.p, RECORD_OBJECT_AT, "listed point offset")?;
    if r.eq(at, &[0, 0]) {
        return Ok(false);
    }
    r.look_ahead(point_mask_after_head)
}

/// Skips the gap between two counted records that holds a u32 other than zero: eight zero
/// bytes, that u32 and the u32 index of the next record, in front of its attribute record. A
/// record's own reading already skips the gap that holds zero there.
fn skip_record_gap(r: &mut Reader<'_>) {
    if r.zeros(r.p, 8)
        && off(r.p, 12).is_some_and(|p| r.pu32(p).is_ok_and(|w| (1..16).contains(&w)))
        && off(r.p, 16).is_some_and(|p| isattr(r, p))
    {
        r.skip(16);
    }
}

fn point_mask_after_head(r: &mut Reader<'_>) -> Res<bool> {
    rhead(r)?;
    let mask = r.pu16(r.p)?;
    let tail = at_off(r.p, 8, "point mask tail offset")?;
    Ok(POINT_COORDINATE_MASKS.contains(&mask) && !r.eq(tail, &F64_MINUS_ONE))
}

fn pattern_handle_at(reader: &Reader<'_>, at: usize) -> bool {
    let Some(cell) = reader.tag_end(at).checked_sub(2) else {
        return false;
    };
    let Some(sentinel) = cell.checked_add(handle_cell::SENTINEL) else {
        return false;
    };
    let Some(zero_tail) = cell.checked_add(handle_cell::ZERO_TAIL) else {
        return false;
    };
    known_handle_at(reader, at) && reader.eq(sentinel, &[0xff; 4]) && reader.zeros(zero_tail, 4)
}

fn pattern_member_at(reader: &Reader<'_>, at: usize) -> bool {
    let Some(head) = at.checked_add(pattern_member::HEAD) else {
        return false;
    };
    let relation_type = if before_named_string(reader) {
        let Some(rt) = head.checked_add(relation_head::RELATION_TYPE) else {
            return false;
        };
        rt
    } else {
        let Some(flag_at) = head.checked_add(relation_head_10000::FLAG) else {
            return false;
        };
        if !reader.pu16(flag_at).is_ok_and(|flag| flag <= 1) {
            return false;
        }
        let Some(rt) = head.checked_add(relation_head_10000::RELATION_TYPE) else {
            return false;
        };
        rt
    };
    let Some(minus_one) = at.checked_add(pattern_member::MINUS_ONE) else {
        return false;
    };
    let Some(first_handle) = at.checked_add(pattern_member::FIRST_HANDLE) else {
        return false;
    };
    let Some(second_handle) = at.checked_add(pattern_member::SECOND_HANDLE) else {
        return false;
    };
    let Some(operand_zeros) = at.checked_add(pattern_member::OPERAND_ZEROS) else {
        return false;
    };
    let Some(operand_ff) = at.checked_add(pattern_member::OPERAND_FF) else {
        return false;
    };
    let Some(tail_zeros) = at.checked_add(pattern_member::TAIL_ZEROS) else {
        return false;
    };
    reader.zeros(at, pattern_member::MINUS_ONE)
        && reader.eq(minus_one, &[0xff; 4])
        && reader.zeros(head, relation_head::ZEROS_VALUE.len())
        && reader.pu32(relation_type).is_ok_and(|kind| kind == 57)
        && pattern_handle_at(reader, first_handle)
        && pattern_handle_at(reader, second_handle)
        && reader.zeros(operand_zeros, 6)
        && reader.eq(operand_ff, &[0xff; 8])
        && reader.zeros(tail_zeros, 24)
        && reader.slice(at, pattern_member::LEN).len() == pattern_member::LEN
}

fn pattern_relations_follow(reader: &Reader<'_>) -> bool {
    if ver_or(reader, u32::MAX) >= 11000 {
        return false;
    }
    let Ok(count) = reader.pu16(reader.p) else {
        return false;
    };
    if !(1..=4096).contains(&count) {
        return false;
    }
    let Some(mut at) = reader.p.checked_add(2) else {
        return false;
    };
    for _ in 0..count {
        if !pattern_member_at(reader, at) {
            return false;
        }
        let Some(next) = at.checked_add(pattern_member::LEN) else {
            return false;
        };
        at = next;
    }
    true
}

fn block_map_follows(reader: &Reader<'_>) -> Res<bool> {
    if reader.pu32(reader.p).ok() != Some(block_map::COUNT_VALUE) {
        return Ok(false);
    }
    let id_at = at_off(reader.p, block_map::IDENTIFIER, "block map identifier")?;
    let identifier = reader.pu32(id_at)?;
    let at = at_off(reader.p, block_map::LEN, "block map len")?;
    if identifier <= block_map::COUNT_VALUE
        || !reader.eq(at, &[0xff, 0xff])
        || !isclass(reader, at, &["sgBlock"])?
    {
        return Ok(false);
    }
    let name_len_at = at_off(at, class_head::NAME_LENGTH, "block map name length")?;
    let body = at
        .checked_add(class_head::LEN)
        .and_then(|p| p.checked_add(usize::from(reader.pu16(name_len_at).ok()?)))
        .ok_or_else(|| bad("block map body"))?;
    let zero_at = at_off(body, block_head::ZERO, "block map zero")?;
    let body_id_at = at_off(body, block_head::IDENTIFIER, "block map body id")?;
    Ok(reader.pu32(zero_at)? == block_head::ZERO_VALUE && reader.pu32(body_id_at)? == identifier)
}

/// Where the two i32 `-12345` of a handle block stand from the end of the component's reference, in a file whose
/// `swVersion` is below 10000.
const SHORT_BLOCK_PAIR_AT: usize = 82;

const SHORT_BLOCK_VERSION_AT: usize = 94;

const SHORT_BLOCK_SKIP: usize = 54;

const NAMED_VERTEX_LEAD: usize = 6;

/// How much nearer to the component the handle block of a vertex with a name stands in a file of
/// `swVersion` below 10000.
const NAMED_VERTEX_NEAR: usize = 4;

/// The bytes a named handle block lacks below `swVersion` 9000 before the position the reader
/// holds: its two-sentinel form states its fields from the block's own first byte.
const NAMED_HANDLE_EARLY_LEAD: usize = 4;

fn named_block_len(reader: &Reader<'_>) -> usize {
    if before_handle_gap(reader) {
        NAMED_HANDLE_EARLY_LEAD + named_handle_9000::LEN
    } else {
        two_word::LEN
    }
}

/// Whether the named handle block at `block` holds two other u32 in place of its two i32 `-12345`:
/// a non-zero pair, u32 `0`, a handle-block version, zero bytes and the name's string marker at
/// [`named_block_len`].
fn named_words_block(reader: &Reader<'_>, block: usize) -> bool {
    let len = named_block_len(reader);
    let Some(first_word) = block.checked_add(two_word::FIRST_WORD) else {
        return false;
    };
    let Some(reserved) = block.checked_add(two_word::RESERVED) else {
        return false;
    };
    let Some(version) = block.checked_add(two_word::VERSION) else {
        return false;
    };
    let Some(tail) = block.checked_add(two_word::TAIL) else {
        return false;
    };
    let Some(tail_len) = len.checked_sub(two_word::TAIL) else {
        return false;
    };
    let Some(marker) = block.checked_add(len) else {
        return false;
    };
    !reader.zeros(first_word, two_word::RESERVED - two_word::FIRST_WORD)
        && reader.zeros(reserved, two_word::VERSION - two_word::RESERVED)
        && isver(reader, version)
        && reader.zeros(tail, tail_len)
        && reader.eq(marker, &STRING_MARKER)
}

fn named_zero_version_block(reader: &Reader<'_>, at: usize) -> bool {
    let Some(first_sentinel) = at.checked_add(named_handle::FIRST_SENTINEL) else {
        return false;
    };
    let Some(reserved) = at.checked_add(named_handle::RESERVED) else {
        return false;
    };
    let Some(marker) = at.checked_add(named_handle::LEN) else {
        return false;
    };
    reader.eq(first_sentinel, &M12345[..8])
        && reader.zeros(reserved, named_handle::LEN - named_handle::RESERVED)
        && reader.eq(marker, &STRING_MARKER)
}

fn in_spatial_dim_handle(r: &Reader<'_>) -> bool {
    r.open
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|(class, _)| &**class == SPATIAL_DIM_HANDLE)
}

fn compact_mirror_plane_follows(reader: &Reader<'_>) -> bool {
    let at = reader.p;
    let Some(sentinels) = at.checked_add(compact_plane::SENTINELS) else {
        return false;
    };
    let Some(reserved) = at.checked_add(compact_plane::RESERVED) else {
        return false;
    };
    let Some(frame_flag) = at.checked_add(compact_plane::FRAME_FLAG) else {
        return false;
    };
    let Some(scale) = at.checked_add(compact_plane::SCALE) else {
        return false;
    };
    let Some(trailer) = at.checked_add(compact_plane::TRAILER) else {
        return false;
    };
    ver_or(reader, 0) == 9000
        && reader.eq(at, &[0, 0, 2, 0, 0, 0, 1, 0, 0, 0])
        && reader.eq(sentinels, &M12345[..8])
        && reader.zeros(reserved, 16)
        && reader.eq(frame_flag, &[1])
        && reader.pf64(scale).is_ok_and(|scale| scale == 1.0)
        && reader.zeros(trailer, 21)
}

fn compact_mirror_plane(reader: &mut Reader<'_>) -> Res<V> {
    reader.skip(compact_plane::BOUNDS);
    for _ in 0..4 {
        reader.f64()?;
    }
    let plane = f64s(reader, 6)?;
    super::frame::frame(reader, "compact mirror plane")?;
    reader.expect_zeros(21, "compact mirror plane trailer")?;
    Ok(plane)
}

const BLOCK_DEFINITION_ZEROS: [usize; 2] = [6, 8];

const SETTINGS_BLOCK: usize = 76;

const SETTINGS_BLOCK_LEAD: usize = 2;

/// The bytes of a sketch's settings block for the reader's swVersion: 74 from 6000 up to 7000
/// and 70 below 6000, where the block holds one u32 less.
fn settings_block(reader: &Reader<'_>) -> usize {
    match ver_or(reader, 0) {
        1..6000 => SETTINGS_BLOCK - 6,
        6000..7000 => SETTINGS_BLOCK - 2,
        _ => SETTINGS_BLOCK,
    }
}

fn settings_block_length(reader: &Reader<'_>) -> usize {
    let ver = ver_or(reader, 0);
    let mut length = if ver >= 19000 {
        78
    } else {
        settings_block(reader)
    };
    if !off(reader.p, length).is_some_and(|p| reader.eq(p, &STRING_MARKER)) {
        if let Some(found) = [76_usize, 78]
            .into_iter()
            .find(|&other| off(reader.p, other).is_some_and(|p| reader.eq(p, &STRING_MARKER)))
        {
            length = found;
        } else if let Some(found) = (2_usize..=SETTINGS_ZERO_LEAD).step_by(2).find_map(|lead| {
            [settings_block(reader), 76, 78]
                .into_iter()
                .find(|&other| {
                    reader.zeros(reader.p, lead)
                        && off(reader.p, lead).is_some_and(|p| !reader.zeros(p, 1))
                        && reader
                            .p
                            .checked_add(lead)
                            .and_then(|p| p.checked_add(other))
                            .is_some_and(|p| reader.eq(p, &STRING_MARKER))
                })
                .and_then(|other| lead.checked_add(other))
        }) {
            length = found;
        }
    }
    length
}

/// Whether the four zero bytes in front of a sketch's settings block lie behind the
/// reader's position: the four bytes before it are zero, the bytes at it are not, and
/// the block, with or without its two leading zero bytes, ends at a `CString`.
fn settings_zeros_behind(reader: &Reader<'_>) -> bool {
    let at = reader.p;
    if reader.zeros(at, 4) || !sub(at, 4).is_some_and(|back| reader.zeros(back, 4)) {
        return false;
    }
    let block = settings_block(reader);
    off(at, block).is_some_and(|p| reader.eq(p, &STRING_MARKER))
        || (reader.zeros(at, SETTINGS_BLOCK_LEAD)
            && at
                .checked_add(SETTINGS_BLOCK_LEAD)
                .and_then(|p| p.checked_add(block))
                .is_some_and(|p| reader.eq(p, &STRING_MARKER)))
}

mod face_support;

#[cfg(test)]
mod tests;

use super::feature::dimension::tail_displays;
use std::sync::Arc;

use super::super::reader::{
    applied, bad, ClassTable, GlyphOutline, Ptr, Reader, Res, Stop, TextSize, WalkedCharFormat,
    WalkedCharacter, WalkedEntry, WalkedForm, WalkedGroup, WalkedMember, WalkedOffset,
    WalkedRecordKind, WalkedRow, WalkedSketch, WalkedText, V,
};
use super::feature::dimension::SPATIAL_DIM_HANDLE;
use super::feature::ref_plane::context_component_at;
use super::feature::{
    before_named_string, class_ends_with, class_name_at, contour_group_at,
    FIRST_BLOCK_CONTAINER_VERSION, GROUP_ID_BASE,
};
use super::feature::{
    feature, isclass, isver, objat, object_after_zeros, ver_or, M12345, TWO_HANDLE_RUN, UCS,
};
use super::frame::{frame, frame_end, plane_trailer, PLANE_TRAILER_LEADS, SECOND_FRAME_LEAD};
use super::refs::{handle_run, handle_run_end, refblock, version_tail};
use crate::framed_string::MARKER as STRING_MARKER;
use crate::layout::block_definition_identity as block_identity;
use crate::layout::box_plane_value_tail as value_tail;
use crate::layout::compact_mirror_plane_tail as compact_plane;
use crate::layout::compact_plane_box_lead_before_9000 as plane_box_9000;
use crate::layout::context_vertex_name_tail as name_tail;
use crate::layout::edge_context_lead_narrow as edge_lead_narrow;
use crate::layout::face_support_two_sentinel as wide_support;
use crate::layout::face_support_two_sentinel_narrow as narrow_support;
use crate::layout::mfc_new_class_header as class_head;
use crate::layout::named_two_sentinel_sketch_handle as named_handle;
use crate::layout::named_two_sentinel_sketch_handle_before_9000 as named_handle_9000;
use crate::layout::named_two_word_sketch_handle as two_word;
use crate::layout::relation_handle_cell_narrow as handle_cell;
use crate::layout::sketch_block_map_entry as block_map;
use crate::layout::sketch_block_object_head as block_head;
use crate::layout::sketch_dimension_tail_before_8000 as dim_tail_8000;
use crate::layout::sketch_group_member as group_member;
use crate::layout::sketch_pattern_member_relation as pattern_member;
use crate::layout::sketch_relation_head_10000 as relation_head_10000;
use crate::layout::sketch_relation_head_before_10000 as relation_head;
use crate::layout::three_sentinel_box_block as sentinel_box;
use crate::word::{tagword, CLASS_TAG_BIT};

/// The first `swVersion` whose two-sentinel handle blocks write eight more zero bytes after their
/// version: before a plane's box or geometry, a named handle's name or a temporary axis's values
/// (§2.3).
const HANDLE_GAP_VERSION: u32 = 9000;

/// Whether the reader's file declares a `swVersion` below [`HANDLE_GAP_VERSION`]. A stream of no
/// declared version reads as the later layout.
pub(crate) fn before_handle_gap(r: &Reader<'_>) -> bool {
    ver_or(r, HANDLE_GAP_VERSION) < HANDLE_GAP_VERSION
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SketchState(u8, u8);

impl SketchState {
    const MIRROR: u8 = 1 << 0;
    const BYREF: u8 = 1 << 1;
    const DIMLAST: u8 = 1 << 2;
    const PGMDONE: u8 = 1 << 3;
    const THREE_D: u8 = 1 << 4;
    const HANDLE_UNITS: u8 = 1 << 5;
    const PATTERN_DIRECTION: u8 = 1 << 6;
    const BODY_LIST: u8 = 1 << 7;
    const PLANE_3D: u8 = 1 << 0;
    const REF_PLANE: u8 = 1 << 1;
    const END_DIRECTION: u8 = 1 << 2;
    const CYLINDER_3D: u8 = 1 << 3;
    const UPTOFACE_TARGET: u8 = 1 << 4;

    pub(crate) fn uptoface_target(self) -> bool {
        self.1 & Self::UPTOFACE_TARGET != 0
    }

    pub(crate) fn set_uptoface_target(&mut self, value: bool) {
        if value {
            self.1 |= Self::UPTOFACE_TARGET;
        } else {
            self.1 &= !Self::UPTOFACE_TARGET;
        }
    }

    pub(crate) fn body_list(self) -> bool {
        self.0 & Self::BODY_LIST != 0
    }

    pub(crate) fn set_body_list(&mut self, value: bool) {
        self.set(Self::BODY_LIST, value);
    }

    pub(crate) fn pattern_direction(self) -> bool {
        self.0 & Self::PATTERN_DIRECTION != 0
    }

    pub(crate) fn set_pattern_direction(&mut self, value: bool) {
        self.set(Self::PATTERN_DIRECTION, value);
    }

    pub(crate) fn handle_units(self) -> bool {
        self.0 & Self::HANDLE_UNITS != 0
    }

    pub(crate) fn set_handle_units(&mut self, value: bool) {
        self.set(Self::HANDLE_UNITS, value);
    }

    pub(crate) fn mirror(self) -> bool {
        self.0 & Self::MIRROR != 0
    }

    pub(crate) fn set_mirror(&mut self, value: bool) {
        self.set(Self::MIRROR, value);
    }

    pub(crate) fn byref(self) -> bool {
        self.0 & Self::BYREF != 0
    }

    pub(crate) fn set_byref(&mut self, value: bool) {
        self.set(Self::BYREF, value);
    }

    pub(crate) fn dimlast(self) -> bool {
        self.0 & Self::DIMLAST != 0
    }

    pub(crate) fn set_dimlast(&mut self, value: bool) {
        self.set(Self::DIMLAST, value);
    }

    pub(crate) fn pgmdone(self) -> bool {
        self.0 & Self::PGMDONE != 0
    }

    pub(crate) fn set_pgmdone(&mut self, value: bool) {
        self.set(Self::PGMDONE, value);
    }

    pub(crate) fn three_d(self) -> bool {
        self.0 & Self::THREE_D != 0
    }

    pub(crate) fn set_three_d(&mut self, value: bool) {
        self.set(Self::THREE_D, value);
    }

    pub(crate) fn plane_3d(self) -> bool {
        self.1 & Self::PLANE_3D != 0
    }

    pub(crate) fn cylinder_3d(self) -> bool {
        self.1 & Self::CYLINDER_3D != 0
    }

    pub(crate) fn set_cylinder_3d(&mut self, value: bool) {
        if value {
            self.1 |= Self::CYLINDER_3D;
        } else {
            self.1 &= !Self::CYLINDER_3D;
        }
    }

    pub(crate) fn set_plane_3d(&mut self, value: bool) {
        if value {
            self.1 |= Self::PLANE_3D;
        } else {
            self.1 &= !Self::PLANE_3D;
        }
    }

    pub(crate) fn ref_plane(self) -> bool {
        self.1 & Self::REF_PLANE != 0
    }

    pub(crate) fn set_ref_plane(&mut self, value: bool) {
        if value {
            self.1 |= Self::REF_PLANE;
        } else {
            self.1 &= !Self::REF_PLANE;
        }
    }

    pub(crate) fn end_direction(self) -> bool {
        self.1 & Self::END_DIRECTION != 0
    }

    pub(crate) fn set_end_direction(&mut self, value: bool) {
        if value {
            self.1 |= Self::END_DIRECTION;
        } else {
            self.1 &= !Self::END_DIRECTION;
        }
    }

    fn set(&mut self, flag: u8, value: bool) {
        if value {
            self.0 |= flag;
        } else {
            self.0 &= !flag;
        }
    }
}

const UNIT_VECTOR_TOLERANCE: f64 = 1e-6;

fn isattr(r: &Reader<'_>, p: usize) -> bool {
    r.eq(p, &[0xff, 0xff])
        && off(p, 5).is_some_and(|at| r.ffs(at, 4))
        && off(p, 13).is_some_and(|at| r.eq(at, &[0x00, 0x00, 0x80, 0xbf]))
}

/// Three i32 -12345.
fn zeros12_then(tail: &[u8]) -> Vec<u8> {
    let mut x = vec![0; 12];
    x.extend_from_slice(tail);
    x
}

fn zeros0(r: &Reader<'_>, p: usize, z: usize) -> bool {
    z == 0 || r.zeros(p, z)
}

fn f64s(r: &mut Reader<'_>, n: usize) -> Res<V> {
    super::feature::f64s(r, n).map(V::List)
}

fn close_curve_record(reader: &mut Reader<'_>, mut value: V) -> Res<V> {
    let class = reader.u16()?;
    let distance = reader.u32()?;
    let id = reader.u32()?;
    value.set("c", V::from(class));
    value.set("d", V::from(distance));
    value.set("id", V::from(id));
    Ok(value)
}

const HANDLE_PLACEHOLDER: u16 = 0x777f;

/// The u32 `-1` a polygon's placeholder handle writes after its i32.
const PLACEHOLDER_WORD: u32 = 0xffff_ffff;

fn is_placeholder(x: &Ptr) -> bool {
    x.is_obj() && x.value() == Some(&V::Int(0x777f))
}

/// The first `swVersion` whose handle objects write a u32 after their i32.
const HANDLE_WORD_VERSION: u32 = 7000;

/// Whether the handle objects of the reader's file write a u32 after their i32.
fn handle_word(r: &Reader<'_>) -> bool {
    ver_or(r, HANDLE_WORD_VERSION) >= HANDLE_WORD_VERSION
}

pub(crate) fn handle(r: &mut Reader<'_>) -> Res<V> {
    let slot = r.u16()?;
    let m1 = r.u32()?;
    if !handle_word(r) {
        if m1 != 0xffff_ffff && m1 != 0xffff_fffe {
            return Err(bad("handle -1"));
        }
        return Ok(V::from(slot));
    }
    let z = r.u32()?;
    if slot == HANDLE_PLACEHOLDER
        && m1 != 0xffff_ffff
        && m1 != 0xffff_fffe
        && z == 0xffff_ffff
        && r.zeros(r.p, 4)
    {
        r.skip(4);
        return Ok(V::from(slot));
    }
    if m1 != 0xffff_ffff && m1 != 0xffff_fffe && !(m1 < 4096 && z == 0) {
        return Err(bad("handle -1"));
    }
    Ok(V::from(slot))
}

/// The eight zero bytes after a sketch record's f64. A record whose curve
/// words and f64 `-1` follow the f64 at once writes none.
fn record_zeros(r: &mut Reader<'_>) -> Res<()> {
    if !r.zeros(r.p, 8) && off(r.p, 8).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == -1.0)) {
        return Ok(());
    }
    r.expect_zeros(8, "record zeros 2")
}

/// The bytes a curve-type-1 spline writes after its point list: eight zero
/// bytes, two f64 `-1000`, 70 zero bytes, i32 `-1` and 36 zero bytes.
/// The most zero bytes before the body of a spline.
const SPLINE_BODY_ZEROS: usize = 64;
const PLAIN_SPLINE_TAIL: usize = 134;
/// The offset of that tail's i32 `-1`.
const PLAIN_SPLINE_MINUS_ONE: usize = 94;
/// The f64 `-1000` a spline writes after its point list.
const SPLINE_SENTINEL: f64 = -1000.0;

fn plain_spline_tail(r: &Reader<'_>) -> Res<bool> {
    let p = r.p;
    let Some(s1) = p.checked_add(8) else {
        return Ok(false);
    };
    let Some(s2) = p.checked_add(16) else {
        return Ok(false);
    };
    let Some(z1) = p.checked_add(24) else {
        return Ok(false);
    };
    let Some(m1) = p.checked_add(PLAIN_SPLINE_MINUS_ONE) else {
        return Ok(false);
    };
    let Some(z2) = p.checked_add(PLAIN_SPLINE_MINUS_ONE + 4) else {
        return Ok(false);
    };
    Ok(r.zeros(p, 8)
        && r.pf64(s1)? == SPLINE_SENTINEL
        && r.pf64(s2)? == SPLINE_SENTINEL
        && r.zeros(z1, PLAIN_SPLINE_MINUS_ONE - 24)
        && r.ffs(m1, 4)
        && r.zeros(z2, PLAIN_SPLINE_TAIL - PLAIN_SPLINE_MINUS_ONE - 4))
}

const FIT_LIST_TRAILERS: [usize; 8] = [8, 6, 10, 12, 14, 16, 18, 20];
const PLAIN_LIST_TRAILERS: [usize; 2] = [18, 20];
const PLANE_3D_LIST_TRAILERS: [usize; 4] = [24, 20, 14, 12];
/// The zero bytes after a sketch's record list whose last record is a spline
/// with a compressed body.
const BODY_LIST_TRAILERS: [usize; 9] = [12, 14, 16, 18, 22, 24, 34, 36, 10];
const COUNTED_SPLINE_LIST_TRAILERS: [usize; 8] = [36, 34, 22, 24, 18, 16, 20, 10];
const SPLINE_UNWEIGHTED_HEAD: [u8; 16] =
    [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 1, 0, 0, 0];
const SPLINE_UNWEIGHTED_ZEROS: usize = 28;
const FIT_POINTS_MAX: u32 = 4096;
/// The bytes after a spline's fit points: u32 `0`, u32 `1` (or u16 `1`
/// twice) and 28 zero bytes.
const FIT_POINT_TAIL: usize = 36;

/// A spline's fit-point tail: u32 `0`, the point count *n*, the dimension
/// *d* (`2` or `3`), the parameter range, *n* parameters, *n* flag bytes twice, *n* little-endian
/// u32 indices, *n* points of *d* f64, u32 `0`, u32 `1` (or u16 `1` twice) and 28 zero bytes.
fn fit_point_tail(r: &mut Reader<'_>) -> Res<Option<V>> {
    let n_at = at_off(r.p, 4, "fit point count")?;
    let dim_at = at_off(r.p, 8, "fit point dim")?;
    let n = r.pu32(n_at)?;
    let dim = r.pu32(dim_at)?;
    if !r.zeros(r.p, 4) || !(1..=FIT_POINTS_MAX).contains(&n) || !(2..=3).contains(&dim) {
        return Ok(None);
    }
    let count = usize::try_from(n).map_err(|_| bad("fit point count"))?;
    let dim = usize::try_from(dim).map_err(|_| bad("fit point dimension"))?;
    let param_bytes = 8_usize
        .checked_mul(count)
        .ok_or_else(|| bad("fit point params"))?;
    let flag_bytes = 6_usize
        .checked_mul(count)
        .ok_or_else(|| bad("fit point flags"))?;
    let point_count = dim
        .checked_mul(count)
        .ok_or_else(|| bad("fit point values"))?;
    let point_bytes = 8_usize
        .checked_mul(point_count)
        .ok_or_else(|| bad("fit point bytes"))?;
    let end =
        r.p.checked_add(28)
            .and_then(|p| p.checked_add(param_bytes))
            .and_then(|p| p.checked_add(flag_bytes))
            .and_then(|p| p.checked_add(point_bytes))
            .ok_or_else(|| bad("fit point end"))?;
    let Some(end_4) = end.checked_add(4) else {
        return Ok(None);
    };
    let Some(end_8) = end.checked_add(8) else {
        return Ok(None);
    };
    if !(r.zeros(end, 4)
        && (r.eq(end_4, &[1, 0, 0, 0]) || r.eq(end_4, &[1, 0, 1, 0]))
        && r.zeros(end_8, FIT_POINT_TAIL - 8))
    {
        return Ok(None);
    }
    r.skip(12);
    let range = f64s(r, 2)?;
    let parameters = f64s(r, count)?;
    r.skip(
        2_usize
            .checked_mul(count)
            .ok_or_else(|| bad("fit point flag skip"))?,
    );
    let mut indices = Vec::new();
    for _ in 0..count {
        indices.push(V::from(r.u32()?));
    }
    let points = f64s(r, point_count)?;
    r.skip(FIT_POINT_TAIL);
    Ok(Some(V::map([
        ("range", range),
        ("parameters", parameters),
        ("indices", V::List(indices)),
        ("points", points),
    ])))
}

/// The zero bytes between a spline's tolerance and the u16 `1` before its
/// compressed body.
const SPLINE_TOLERANCE_BODY_ZEROS: usize = 14;
/// The zero bytes before a bodyless spline's u16 `1` and tolerance.
const SPLINE_TOLERANCE_LEADS: [usize; 2] = [8, 10];
const SPLINE_TOLERANCE_ZEROS: usize = 20;

const SPLINE_FLAG_MAX: u32 = 16;

/// Whether a spline record's words after its end handles stand at `at`: two
/// u16 flags, each `0` or `1`, and a small u32.
pub(crate) fn spline_flags(reader: &Reader<'_>, at: usize) -> bool {
    reader.pu16(at).is_ok_and(|w| w <= 1)
        && off(at, 2).is_some_and(|p| reader.pu16(p).is_ok_and(|w| w <= 1))
        && off(at, 4).is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= SPLINE_FLAG_MAX))
}

const PARABOLA_LIST_TRAILERS: [usize; 2] = [16, 14];

/// The two placeholder handles (i32 `-2`) a parabola record writes after its
/// point indices.
const PARABOLA_HANDLES: [u8; 8] = [0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff];

/// The offset of a plane record's u16 `0x100` before its name: u32 `4` (or `5`),
/// seven zero bytes, f64 `1` and two nine-f64 frames.
const PLANE_RECORD_NAME_AT: usize = 11 + 8 + 18 * 8;
/// The u16 `0x100` before a plane record's name.
const PLANE_RECORD_NAME_MARK: [u8; 2] = [0, 1];

/// Whether a plane record stands at `at`: u32 `4`, seven zero bytes and f64
/// `1` after a pointer that held a `mo3DPlaneBackedUpData_c`, or after one
/// that held a `moCompRefPlane_c` when u16 `0x100` and the plane name stand
/// at their offset (also after a null pointer or a converted entity, `bare`).
fn plane_record_at(r: &Reader<'_>, at: usize, bare: bool) -> bool {
    let named = (r.st.sk.ref_plane() || bare)
        && off(at, PLANE_RECORD_NAME_AT).is_some_and(|p| r.eq(p, &PLANE_RECORD_NAME_MARK))
        && off(at, PLANE_RECORD_NAME_AT + 2).is_some_and(|p| r.eq(p, &STRING_MARKER));
    (r.st.sk.plane_3d() || named)
        && r.pu32(at).is_ok_and(|w| w == 4 || w == 5)
        && off(at, 4).is_some_and(|p| r.zeros(p, 7))
        && off(at, 11).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
}

fn bare_plane_owner(ext: &Ptr) -> bool {
    ext.is_null() || ext.obj_class() == Some("sgExtEnt_c")
}

const CYLINDER_VALUES: usize = 7;

/// Whether a cylinder face's record body stands at `at` after a pointer that held a
/// `mo3DCylinderBackedUpData_c`: seven finite f64 and u32 `0`.
fn cylinder_record_at(r: &Reader<'_>, at: usize) -> bool {
    r.st.sk.cylinder_3d()
        && (0..CYLINDER_VALUES).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && off(at, 8 * CYLINDER_VALUES).is_some_and(|p| r.zeros(p, 4))
}

/// `mo3DCylinderBackedUpData_c`: a cylinder as seven f64.
pub(crate) fn cylinderbackup(r: &mut Reader<'_>) -> Res<V> {
    let values = f64s(r, CYLINDER_VALUES)?;
    r.st.sk.set_cylinder_3d(true);
    Ok(values)
}

fn rhead(r: &mut Reader<'_>) -> Res<V> {
    if !isattr(r, r.p) {
        return Err(bad(format!("no attribute record at +{}", r.p)));
    }
    r.skip(17);
    let kind = r.u32()?;
    r.expect_bytes(&[0, 0], "")?;
    let la = r.u16()?;
    let lb = r.u16()?;
    let role = r.u16()?;
    let state = r.u16()?;
    if !r.eq(r.p, &[0x00, 0x00, 0x80, 0xbf]) {
        return Err(bad("record f32 -1"));
    }
    r.skip(4);
    r.st.sk.set_plane_3d(false);
    r.st.sk.set_ref_plane(false);
    r.st.sk.set_cylinder_3d(false);
    let ext = r.ptr(None)?;
    if plane_record_at(r, r.p, bare_plane_owner(&ext)) {
        r.skip(PLANE_RECORD_NAME_AT);
        r.u16()?;
        let name = r.cstring()?;
        r.expect_zeros(8, "3D plane record zeros")?;
        let point = r.u8()?;
        if point > 1 {
            return Err(bad(format!("3D plane record flag at +{}", r.p)));
        }
        if point == 1 {
            f64s(r, 3)?;
        }
        r.expect_zeros(4, "3D plane record u32 0")?;
        return Ok(V::map([
            ("kind", V::from(kind)),
            ("la", V::from(la)),
            ("lb", V::from(lb)),
            ("role", V::from(role)),
            ("state", V::from(state)),
            ("ext", V::from(ext)),
            ("sel", V::from(0_u16)),
            ("name", V::Str(name)),
            ("plane3d", V::Bool(true)),
        ]));
    }
    let sel = r.u16()?;
    let mode = r.pu16(r.p)?;
    r.skip(9);
    r.f64()?;
    let w = r.pu16(r.p)?;
    // Before 11000 the endpoint indices, a u32 and the f64 `-1` follow at once; the f64 stands 8
    // bytes on, where the later form holds its endpoint indices and u32.
    // A cylinder record's eight zero bytes stand before its seven f64, whichever value the first is.
    let endpoints_first =
        !r.st.sk.cylinder_3d() && off(r.p, 8).is_some_and(|p| r.eq(p, &F64_MINUS_ONE));
    if !endpoints_first && (r.eq(r.p, &[0, 0]) || w >= 0x100) {
        // Before 11000 the next word is the tag .
        record_zeros(r)?;
    }
    Ok(V::map([
        ("kind", V::from(kind)),
        ("la", V::from(la)),
        ("lb", V::from(lb)),
        ("role", V::from(role)),
        ("state", V::from(state)),
        ("ext", V::from(ext)),
        ("sel", V::from(sel)),
        ("mode", V::from(mode)),
    ]))
}

const FACE_RECORD_ZEROS: usize = 8;
const FACE_LIST_TRAILER: usize = 18;

/// The zero bytes after a bare style spline's two f64 `-1000` before its i32 `-1`.
const BARE_STYLE_LEAD: usize = 70;
/// The zero bytes after that i32 `-1`.
const BARE_STYLE_TAIL: usize = 36;

const EMPTY_SPLINE_CLOSE: usize = 10;
/// The zero bytes before a spline's closing words when those words are not zero.
const EMPTY_SPLINE_CLOSE_LEAD: usize = 4;

/// The record mode word of a curve that writes a direction after its f64 `-1`.
const DIRECTED_MODE: u16 = 0x0210;
const DIRECTED_ZEROS: usize = 8;

pub(crate) fn line(reader: &mut Reader<'_>) -> Res<V> {
    let mut value = rhead(reader)?;
    if value.get("plane3d").truthy() {
        return Ok(value);
    }
    if cylinder_record_at(reader, reader.p) {
        // A record of a cylinder face: the cylinder's seven f64 and u32 `0`.
        let cylinder = f64s(reader, CYLINDER_VALUES)?;
        reader.skip(4);
        value.set("cylinder", cylinder);
        return Ok(value);
    }
    if let Some(face_start) = reader.p.checked_sub(FACE_RECORD_ZEROS) {
        if reader.zeros(
            face_start,
            FACE_RECORD_ZEROS + FACE_LIST_TRAILER - FACE_RECORD_ZEROS,
        ) && off(reader.p, FACE_LIST_TRAILER - FACE_RECORD_ZEROS)
            .is_some_and(|p| okat(reader, p).unwrap_or(false))
        {
            // A face record ends with its f64: the list's trailer zero bytes and a dimension or
            // relation count follow.
            reader.p = face_start;
            value.set("face", V::Bool(true));
            return Ok(value);
        }
    }
    if reader.zeros(reader.p, 4)
        && off(reader.p, 4).is_some_and(|p| reader.pu32(p).is_ok_and(|w| (1..16).contains(&w)))
        && off(reader.p, 8).is_some_and(|p| isattr(reader, p))
    {
        // A record with no curve: u32 `0` and a small u32 before the next record.
        reader.skip(4);
        value.set("bare", V::from(reader.u32()?));
        return Ok(value);
    }
    let i0 = reader.u16()?;
    let i1 = reader.u16()?;
    let first = reader.u32()?;
    value.set("i0", V::from(i0));
    value.set("i1", V::from(i1));
    value.set("a", V::from(first));
    if i1 == 0xffff
        && first == 0xffff_fffe
        && reader.zeros(reader.p, 4)
        && off(reader.p, 4).is_some_and(|p| reader.eq(p, &F64_MINUS_ONE))
    {
        reader.skip(4);
    }
    let m1 = reader.f64()?;
    let fe4 = [
        0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff,
        0xff,
    ];
    let spline_follows = reader.eq(reader.p, &[2, 0, 0, 0])
        && off(reader.p, 6).is_some_and(|p| {
            isclass(reader, p, &["cptsSplineList_c", "modifSplineList_c"]).unwrap_or(false)
        });
    if m1 != -1.0
        && !spline_follows
        && !(reader.eq(reader.p, &[1, 0]) && off(reader.p, 6).is_some_and(|p| reader.eq(p, &fe4)))
    {
        return Err(bad(format!("curve f64 -1 at +{}", reader.p)));
    }
    if value.get("mode") == &V::Int(i64::from(DIRECTED_MODE)) {
        // A unit direction (two f64) and eight zero bytes before the curve words.
        let direction = f64s(reader, 2)?;
        reader.expect_zeros(DIRECTED_ZEROS, "curve direction zero bytes")?;
        value.set("direction", direction);
    }
    if isclass(reader, reader.p, &["moDimText_c"])? {
        value.set("b", V::from("text"));
        let text = reader.ptr(None)?;
        value.set("text", V::from(text));
        return Ok(value);
    }
    let second = reader.u16()?;
    value.set("b", V::from(second));
    let fe = [0xfe, 0xff, 0xff, 0xff];
    let conic = reader.eq(reader.p, &[0, 0])
        && off(reader.p, 6).is_some_and(|p| reader.eq(p, &PARABOLA_HANDLES));
    // A line's two point indices (u32) followed by i32 `-2` also open with u16 `2`.
    let spline = (second == 2
        && !(reader.zeros(reader.p, 2) && off(reader.p, 6).is_some_and(|p| reader.eq(p, &fe))))
        || (second <= 1
            && reader.eq(reader.p, &[0, 0])
            && off(reader.p, 4).is_some_and(|p| {
                isclass(reader, p, &["cptsSplineList_c", "modifSplineList_c"]).unwrap_or(false)
            }));
    // A style spline with no control point list: u16 `0`, u16 `0xffff`, a null pointer, eight
    // bytes and two f64 `-1000`.
    let bare_style = second == 1
        && reader.eq(reader.p, &[0, 0, 0xff, 0xff])
        && off(reader.p, 4).is_some_and(|p| reader.zeros(p, 2))
        && off(reader.p, 14).is_some_and(|p| reader.pf64(p).is_ok_and(|v| v == -1000.0))
        && off(reader.p, 22).is_some_and(|p| reader.pf64(p).is_ok_and(|v| v == -1000.0));
    if second == 1
        && !off(reader.p, 4).is_some_and(|p| reader.eq(p, &fe))
        && reader.eq(reader.p, &[0, 0])
        && !conic
        && !spline
        && !bare_style
    {
        reader.u16()?;
        let centre = reader.u16()?;
        let mut axes = Vec::new();
        for _ in 0..4 {
            axes.push(V::from(reader.u16()?));
        }
        value.set("ell", V::List(vec![V::from(centre), V::List(axes)]));
        let at = at_off(reader.p, 2, "ellipse tail")?;
        if reader.eq(reader.p, &[0, 0])
            && reader.eq(at, &[0, 0])
            && off(at, 4).is_some_and(|p| reader.eq(p, &[0, 0, 1, 0]))
            && off(at, 16).is_some_and(|p| isattr(reader, p))
        {
            reader.skip(2);
            value.set("c", V::Int(0));
            value.set("d", V::Int(0));
            value.set("id", V::Int(0));
            return Ok(value);
        }
    } else if second == 0xffff
        && reader.eq(reader.p, &[0xff, 0xff])
        && !off(reader.p, 4).is_some_and(|p| reader.eq(p, &fe))
    {
        reader.u16()?;
        let centre = reader.u16()?;
        let mut axes = Vec::new();
        for _ in 0..4 {
            axes.push(V::from(reader.u16()?));
        }
        value.set("ell", V::List(vec![V::from(centre), V::List(axes)]));
        value.set("pell", V::Bool(true));
    } else if (second == 1 && !conic && !spline && !bare_style) || second == 0xffff {
        let x_value = reader.u32()?;
        let mut ys = Vec::new();
        for _ in 0..4 {
            ys.push(V::from(reader.u32()?));
        }
        value.set("arc", V::List(vec![V::from(x_value), V::List(ys)]));
    } else if spline {
        reader.expect_bytes(&[0, 0], "spline u16 0")?;
        let order = reader.u16()?;
        reader.ptr(Some(&["cptsSplineList_c", "modifSplineList_c"]))?;
        if second == 1 && plain_spline_tail(reader)? {
            reader.skip(PLAIN_SPLINE_TAIL);
            value.set("spline", V::List(vec![V::from("plain")]));
            return close_curve_record(reader, value);
        }
        if !spline_flags(reader, reader.p) {
            return Err(bad(format!("spline 1 0 at +{}", reader.p)));
        }
        reader.skip(8);
        reader.f64()?;
        reader.f64()?;
        reader.f64()?;
        reader.u32()?;
        reader.expect_zeros(48, "spline 48 zero")?;
        let knot_flag = reader.u16()?;
        if knot_flag > 1 {
            return Err(bad(format!("spline knot flag {knot_flag}")));
        }
        let nk = reader.u32()?;
        if nk > 4096 {
            return Err(bad("spline knots"));
        }
        for _ in 0..nk {
            reader.f64()?;
        }
        let nc = reader.u32()?;
        if nc > 4096 {
            return Err(bad("spline points"));
        }
        for _ in 0..nc {
            reader.f64()?;
            reader.f64()?;
            reader.f64()?;
        }
        if reader.zeros(reader.p, 4)
            && off(reader.p, 4).is_some_and(|p| reader.pu32(p) == Ok(0))
            && off(reader.p, 8).is_some_and(|p| reader.pu32(p).is_ok_and(|d| (2..=3).contains(&d)))
        {
            // A spline whose geometry may be a compressed Parasolid body: u32 0, u32 0, the
            // dimension (u32 2, or 3 in a 3D sketch), the parameter
            // range, u32 0, u32 1. When a body follows, a zero run (24 or 56 bytes), u16 1 and a blob
            // (00 A 00 B, B = A - 5) stand before it; when none does, the record's tail follows the two u32.
            reader.skip(12);
            reader.f64()?;
            reader.f64()?;
            reader.expect_zeros(4, "spline body u32 0")?;
            reader.u32()?;
            let at = reader.p;
            let stop = at
                .checked_add(reader.zero_run(at, SPLINE_BODY_ZEROS))
                .ok_or_else(|| bad("spline body stop"))?;
            let mut hasbody = false;
            if off(stop, 12).is_some_and(|end| end <= reader.len())
                && reader.eq(stop, &[1, 0])
                && off(stop, 2).is_some_and(|p| reader.eq(p, &[0]))
            {
                let first = reader.pu32(at_off(stop, 3, "spline first")?)?;
                let second = reader.pu32(at_off(stop, 8, "spline second")?)?;
                hasbody = off(stop, 7).is_some_and(|p| reader.eq(p, &[0]))
                    && first.checked_sub(5) == Some(second);
            }
            if hasbody {
                reader.skip(sub_at(stop, reader.p, "spline body skip")?);
                reader.u16()?;
                let data = blob(reader)?;
                let len = match &data {
                    V::Bytes(bytes) => bytes.len(),
                    _ => 0,
                };
                value.set(
                    "spline",
                    V::List(vec![
                        V::from("body"),
                        V::from(i64::try_from(len).map_err(|_| bad("spline length exceeds i64"))?),
                    ]),
                );
            } else if reader.zeros(at, 8)
                && off(at, 8).is_some_and(|p| reader.eq(p, &[1, 0]))
                && off(at, 18).is_some_and(|p| reader.zeros(p, SPLINE_TOLERANCE_BODY_ZEROS))
                && off(at, 18 + SPLINE_TOLERANCE_BODY_ZEROS).is_some_and(|p| reader.eq(p, &[1, 0]))
                && off(at, 20 + SPLINE_TOLERANCE_BODY_ZEROS)
                    .is_some_and(|p| super::feature::isblob(reader, p).unwrap_or(false))
            {
                // A tolerance, then zero bytes, u16 `1` and the compressed
                // body.
                let tol_at = at_off(at, 10, "spline tolerance")?;
                let tolerance = reader.pf64(tol_at)?;
                reader.p = at_off(
                    at,
                    20 + SPLINE_TOLERANCE_BODY_ZEROS,
                    "spline tolerance body",
                )?;
                let data = blob(reader)?;
                let len = match &data {
                    V::Bytes(bytes) => bytes.len(),
                    _ => 0,
                };
                value.set(
                    "spline",
                    V::List(vec![
                        V::from("body"),
                        V::from(i64::try_from(len).map_err(|_| bad("spline length exceeds i64"))?),
                        V::from(tolerance),
                    ]),
                );
            } else if let Some(lead) = SPLINE_TOLERANCE_LEADS.into_iter().find(|&lead| {
                reader.zeros(at, lead)
                    && off(at, lead).is_some_and(|p| reader.eq(p, &[1, 0]))
                    && at
                        .checked_add(lead)
                        .and_then(|p| p.checked_add(10))
                        .is_some_and(|p| reader.zeros(p, SPLINE_TOLERANCE_ZEROS))
            }) {
                // Zero bytes, u16 `1`, a tolerance and zero bytes in place of
                // the body.
                let tol_at = at
                    .checked_add(lead)
                    .and_then(|p| p.checked_add(2))
                    .ok_or_else(|| bad("spline tolerance"))?;
                let tolerance = reader.pf64(tol_at)?;
                reader.p = at
                    .checked_add(lead)
                    .and_then(|p| p.checked_add(10 + SPLINE_TOLERANCE_ZEROS))
                    .ok_or_else(|| bad("spline tolerance end"))?;
                value.set(
                    "spline",
                    V::List(vec![V::from("tolerance"), V::from(tolerance)]),
                );
            } else {
                reader.p = at;
                value.set("spline", V::List(vec![V::from("bodyless")]));
            }
            return close_curve_record(reader, value);
        }
        if reader.eq(reader.p, &SPLINE_UNWEIGHTED_HEAD)
            && reader
                .p
                .checked_add(SPLINE_UNWEIGHTED_HEAD.len())
                .is_some_and(|p| reader.zeros(p, SPLINE_UNWEIGHTED_ZEROS))
        {
            // No weights: u32 `0`, i32 `-1`, u32 `0`, u32 `1` and zero bytes.
            reader.skip(const { SPLINE_UNWEIGHTED_HEAD.len() + SPLINE_UNWEIGHTED_ZEROS });
            value.set("spline", V::List(vec![V::from("unweighted")]));
            return close_curve_record(reader, value);
        }
        if let Some(fit) = fit_point_tail(reader)? {
            value.set("fit", fit);
            return close_curve_record(reader, value);
        }
        reader.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 1, 0, 0, 0],
            "spline 0 -1 1 1",
        )?;
        if reader.u32()? != nc {
            return Err(bad("spline weight count"));
        }
        reader.u32()?;
        reader.f64()?;
        reader.f64()?;
        for _ in 0..nc {
            reader.f64()?;
        }
        let close_lead = if nc == 0
            && reader.zeros(reader.p, EMPTY_SPLINE_CLOSE)
            && off(reader.p, EMPTY_SPLINE_CLOSE + 4).is_some_and(|p| isattr(reader, p))
        {
            Some(0)
        } else if nc == 0
            && reader.zeros(reader.p, EMPTY_SPLINE_CLOSE_LEAD)
            && off(reader.p, EMPTY_SPLINE_CLOSE_LEAD + EMPTY_SPLINE_CLOSE)
                .is_some_and(|p| isattr(reader, p))
        {
            // Four zero bytes before closing words that are not zero.
            Some(EMPTY_SPLINE_CLOSE_LEAD)
        } else {
            None
        };
        if let Some(lead) = close_lead {
            reader.skip(lead);
            // A spline with no control points: the record's closing words follow its weights.
            value.set(
                "spline",
                V::List(vec![V::from(order), V::from(nk), V::from(nc)]),
            );
            return close_curve_record(reader, value);
        }
        reader.expect_zeros(8, "spline 8 zero")?;
        let sf = reader.u16()?;
        reader.f64()?;
        if sf != 0 {
            reader.f64()?;
        }
        if reader.zeros(reader.p, SPLINE_BODY_LEAD)
            && off(reader.p, SPLINE_BODY_LEAD).is_some_and(|p| reader.eq(p, &[1, 0]))
            && off(reader.p, SPLINE_BODY_LEAD + 2)
                .is_some_and(|p| super::feature::isblob(reader, p).unwrap_or(false))
        {
            // Six zero bytes, u16 `1` and a compressed body in place of six of the twelve zero
            // bytes.
            reader.skip(SPLINE_BODY_LEAD + 2);
            value.set("body", blob(reader)?);
        } else {
            reader.expect_zeros(12, "spline 12 zero")?;
        }
        value.set(
            "spline",
            V::List(vec![V::from(order), V::from(nk), V::from(nc)]),
        );
        return close_curve_record(reader, value);
    } else if second == 0x40 || bare_style {
        reader.expect_bytes(&[0, 0], "style spline u16 0")?;
        reader.u16()?;
        let cps = reader.ptr(Some(&["cptsSplineList_c"]))?;
        if bare_style {
            reader.skip(8);
        } else {
            reader.expect_zeros(8, "style spline 8 zero")?;
        }
        let x_value = reader.f64()?;
        let y_value = reader.f64()?;
        if (x_value, y_value) != (-1000.0, -1000.0) {
            return Err(bad("style spline -1000"));
        }
        let mut fixed = vec![0; 60];
        fixed.extend_from_slice(&[1, 0]);
        fixed.extend_from_slice(&[0; 12]);
        fixed.extend_from_slice(&[0xff; 4]);
        fixed.extend_from_slice(&[0; 4]);
        fixed.extend_from_slice(&[1, 0, 0, 0]);
        fixed.extend_from_slice(&[0; 6]);
        if bare_style {
            reader.expect_zeros(BARE_STYLE_LEAD, "bare style spline zero bytes")?;
            reader.expect_bytes(&[0xff; 4], "bare style spline -1")?;
            reader.expect_zeros(BARE_STYLE_TAIL, "bare style spline tail")?;
        } else {
            reader.expect_bytes(&fixed, "style spline fixed")?;
        }
        value.set("style", V::from(cps));
    } else if reader.eq(reader.p, &[0, 0])
        && off(reader.p, 6).is_some_and(|p| reader.eq(p, &PARABOLA_HANDLES))
    {
        // A parabola: the rest of its first point's u32 index, a second
        // point index, two placeholder handles, two f64 and u16 `1`.
        reader.skip(2);
        reader.u32()?;
        reader.skip(PARABOLA_HANDLES.len());
        let a = reader.f64()?;
        let b = reader.f64()?;
        reader.expect_bytes(&[1, 0], "parabola u16 1")?;
        value.set("parabola", V::List(vec![V::from(a), V::from(b)]));
    } else if second != 0 {
        return Err(bad(format!("curve type {second} at +{}", reader.p)));
    }
    close_curve_record(reader, value)
}

fn record(r: &mut Reader<'_>) -> Res<V> {
    if !isattr(r, r.p) {
        return Err(bad(format!("no attribute record at +{}", r.p)));
    }
    r.skip(17);
    let kind = r.u32()?;
    r.expect_bytes(&[0, 0], "")?;
    r.u16()?;
    r.u16()?;
    r.u16()?;
    r.u16()?;
    if !r.eq(r.p, &[0x00, 0x00, 0x80, 0xbf]) {
        return Err(bad("record f32 -1"));
    }
    r.skip(4);
    r.ptr(None)?;
    r.u16()?;
    r.skip(9);
    r.f64()?;
    let w = r.pu16(r.p)?;
    let tag = if !r.eq(r.p, &[0, 0]) && w < 0x100 {
        // Before 11000 the tag word is here .
        r.skip(2);
        w
    } else {
        r.expect_zeros(8, "record zeros 2")?;
        r.u16()?
    };
    r.f64()?;
    r.f64()?;
    if tag & 0x10 == 0 {
        r.f64()?;
    }
    if r.st.sk.three_d() && off(r.p, THREE_D_RECORD_BODY + 4).is_some_and(|p| isattr(r, p)) {
        // A 3D sketch record writes a fixed body after its f64 values.
        let a = r.u16()?;
        let n = r.u16()?;
        let body = r.slice(r.p, THREE_D_RECORD_BODY - 4).to_vec();
        r.skip(THREE_D_RECORD_BODY - 4);
        let id = r.u32()?;
        return Ok(V::map([
            ("kind", V::from(kind)),
            ("tag", V::from(tag)),
            ("a", V::from(a)),
            ("n", V::from(n)),
            ("id", V::from(id)),
            ("body", V::Bytes(body)),
        ]));
    }
    let saved = r.st.sk.three_d().then(|| r.snapshot());
    let a = r.u16()?;
    let n = r.u16()?;
    let mut handles = Vec::new();
    for _ in 0..3 {
        handles.push(r.ptr(None)?);
    }
    if let Some(saved) = saved {
        let extended = off(r.p, THREE_D_RECORD_TAIL)
            .is_some_and(|p| r.zeros(p, THREE_D_EXTENSION_ZEROS))
            && off(r.p, THREE_D_RECORD_TAIL + THREE_D_EXTENSION_ZEROS).is_some_and(|p| {
                r.pu32(p)
                    .is_ok_and(|w| (1..=THREE_D_EXTENSION_WORD_MAX).contains(&w))
            })
            && off(r.p, THREE_D_RECORD_TAIL + THREE_D_EXTENSION + 4).is_some_and(|p| isattr(r, p));
        if off(r.p, THREE_D_RECORD_TAIL).is_some_and(|p| isattr(r, p)) || extended {
            // A 3D sketch record whose handles are objects: the fixed tail
            // follows them.
            let body = r.slice(r.p, THREE_D_RECORD_TAIL - 4).to_vec();
            r.skip(THREE_D_RECORD_TAIL - 4);
            let id = r.u32()?;
            let extension = if extended {
                // Fourteen zero bytes, a small u32, a u16 and a u32.
                r.skip(THREE_D_EXTENSION_ZEROS);
                V::List(vec![
                    V::from(r.u32()?),
                    V::from(r.u16()?),
                    V::from(r.u32()?),
                ])
            } else {
                V::None
            };
            return Ok(V::map([
                ("extension", extension),
                ("kind", V::from(kind)),
                ("tag", V::from(tag)),
                ("a", V::from(a)),
                ("n", V::from(n)),
                (
                    "handles",
                    V::List(handles.into_iter().map(V::from).collect()),
                ),
                ("id", V::from(id)),
                ("body", V::Bytes(body)),
            ]));
        }
        r.restore(saved);
        r.skip(4);
        for _ in 0..3 {
            r.ptr(None)?;
        }
    }
    let m2 = r.u32()?;
    if m2 != 0xffff_fffe && m2 > 0xffff {
        return Err(bad("record -2"));
    }
    r.skip(42);
    let id = r.u32()?;
    if r.zeros(r.p, 12)
        && off(r.p, 12).is_some_and(|p| r.pu32(p).is_ok_and(|w| (1..16).contains(&w)))
        && off(r.p, 16).is_some_and(|p| isattr(r, p))
    {
        r.skip(16);
    }
    Ok(V::map([
        ("kind", V::from(kind)),
        ("tag", V::from(tag)),
        ("a", V::from(a)),
        ("n", V::from(n)),
        ("id", V::from(id)),
    ]))
}

const THREE_D_LIST_TRAILERS: [usize; 2] = [30, 32];
const THREE_D_RECORD_BODY: usize = 72;
const THREE_D_RECORD_TAIL: usize = 66;
const THREE_D_EXTENSION: usize = 24;
const THREE_D_EXTENSION_ZEROS: usize = 14;
const THREE_D_EXTENSION_WORD_MAX: u32 = 16;
fn has_ell(v: &V) -> bool {
    matches!(v, V::Map(map) if map.contains_key("ell"))
}

/// Reads face words with their face reference, bend references and bend lines until none
/// follows. `bent` states whether bend lines can follow; the result, whether bend lines end them.
fn face_words(reader: &mut Reader<'_>, mut after_chains: bool, bent: &mut bool) -> Res<bool> {
    let small_words = |reader: &Reader<'_>, at: usize| {
        (0..4).all(|i| {
            4_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX))
        })
    };
    let mut after_bend = false;
    loop {
        let at = reader.p;
        let leads: &[usize] = if after_bend { &[4, 2, 0] } else { &[2] };
        let lead = if after_bend && flagged_face_at(reader, at) {
            Some((FLAGGED_FACE_LEAD, 4))
        } else if after_chains
            && small_words(reader, at)
            && off(at, 16)
                .is_some_and(|p| isclass(reader, p, &["moSingleFaceRef_w"]).unwrap_or(false))
        {
            // Four small u32 and the face reference after handle chains.
            Some((0, 4))
        } else if let Some(&lead) = leads.iter().find(|&&lead| {
            reader.zeros(at, lead)
                && off(at, lead)
                    .is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX))
                && at
                    .checked_add(lead)
                    .and_then(|p| p.checked_add(16))
                    .is_some_and(|p| objat(reader, p))
        }) {
            Some((lead, 4))
        } else {
            // u16 `0`, a u16 count and that many u32, or one more u32.
            at.checked_add(2)
                .and_then(|p| reader.pu16(p).ok())
                .map(usize::from)
                .filter(|n| (1..=SKETCH_FACE_WORD_COUNT_MAX).contains(n) && reader.zeros(at, 2))
                .and_then(|n| {
                    [Some(n), n.checked_add(1)]
                        .into_iter()
                        .flatten()
                        .find(|&k| {
                            4_usize
                                .checked_mul(k)
                                .and_then(|bytes| at.checked_add(4)?.checked_add(bytes))
                                .is_some_and(|p| objat(reader, p))
                        })
                })
                .map(|k| (4, k))
        };
        after_chains = false;
        if let Some((lead, words)) = lead {
            let word_bytes = 4_usize
                .checked_mul(words)
                .ok_or_else(|| bad("face words length"))?;
            let skip = at_off(lead, word_bytes, "face words skip")?;
            reader.skip(skip);
            reader.ptr(None)?;
            while isclass(reader, reader.p, &["moConstSurfRef_w"])? {
                reader.ptr(None)?;
            }
            after_bend = false;
        } else if isclass(reader, reader.p, &["bentRefArr"])? {
            reader.ptr(None)?;
            *bent = true;
        } else if *bent && ishandle(reader)? {
            bend_lines(reader)?;
            *bent = false;
            after_bend = true;
        } else {
            return Ok(after_bend);
        }
    }
}

/// More zero bytes than a record list trailer and two empty group counts hold.
const LIST_TRAILER_REACH: usize = 64;

/// The zero bytes after a sketch's record list, chosen by its last record:
/// the first length in that record's list whose zero bytes a dimension or
/// relation count follows.
pub(crate) fn list_trailer(reader: &Reader<'_>, lines: &[V]) -> Res<usize> {
    let last = lines.last();
    let spline = |kinds: &[&str]| matches!(last.map(|v| v.get("spline")), Some(V::List(parts)) if parts.first().and_then(V::as_str).is_some_and(|k| kinds.contains(&k)));
    let has = |key: &str| matches!(last, Some(V::Map(map)) if map.contains_key(key));
    let order: &[usize] = if has("fit") {
        &FIT_LIST_TRAILERS
    } else if spline(&["body", "tolerance"]) || has("body") {
        &BODY_LIST_TRAILERS
    } else if spline(&["plain"]) {
        &PLAIN_LIST_TRAILERS
    } else if has("face") || has("cylinder") {
        &[FACE_LIST_TRAILER]
    } else if last.is_some_and(|v| v.get("plane3d").truthy()) {
        &PLANE_3D_LIST_TRAILERS
    } else if reader.st.sk.three_d() {
        &THREE_D_LIST_TRAILERS
    } else if has("parabola") {
        &PARABOLA_LIST_TRAILERS
    } else if last.is_some_and(has_ell) {
        &[20, 24, 22, 18]
    } else if matches!(last.map(|v| v.get("b")), Some(V::Int(1 | 0xffff))) {
        &[22, 24, 36, 34, 18]
    } else if has("spline") {
        &COUNTED_SPLINE_LIST_TRAILERS
    } else {
        &[36, 34, 22, 24, 18]
    };
    // Where the zero run ends at the count of a dimension group, the list ends at most two empty
    // group counts before it.
    let run = (0..=LIST_TRAILER_REACH)
        .step_by(2)
        .find(|&zeros| off(reader.p, zeros).is_some_and(|p| !reader.zeros(p, 2)))
        .filter(|&zeros| {
            reader
                .p
                .checked_add(zeros)
                .and_then(|p| p.checked_add(2))
                .is_some_and(|p| reader.pu16(p).is_ok_and(tagword))
        });
    let counted = run.and_then(|run| {
        [Some(run), run.checked_sub(2), run.checked_sub(4)]
            .into_iter()
            .flatten()
            .find(|zeros| order.contains(zeros))
    });
    if let Some(zeros) = counted {
        return Ok(zeros);
    }
    for &zeros in order {
        if reader.zeros(reader.p, zeros)
            && off(reader.p, zeros).is_some_and(|p| okat(reader, p).unwrap_or(false))
        {
            return Ok(zeros);
        }
    }
    Err(bad(format!("sketch list trailer at +{}", reader.p)))
}

/// The three dimension groups of the sketch `walked`, each a u16 count and its dimensions; returns
/// the number of dimensions.
fn dimension_groups(reader: &mut Reader<'_>, walked: &mut WalkedSketch) -> Res<usize> {
    let mut ndims = 0_usize;
    for gi in 0..3 {
        let found_ = reader.u16()?;
        for i in 0..found_ {
            // The pointer read finds the class of a tag that names no class of the map.
            let unknown = reader
                .class_tag_at(reader.p)
                .is_some_and(|index| !reader.known.contains_key(&index));
            if !unknown && !isdim(reader, reader.p)? {
                if reader.zeros(reader.p, 8) && off(reader.p, 8).is_some_and(|p| reader.ffs(p, 4)) {
                    walked.rows.push(WalkedRow {
                        place: Some((gi, usize::from(i))),
                        ..core(reader, gi)?
                    });
                    ndims = at_off(ndims, 1, "dimension count overflow")?;
                    continue;
                }
                return Err(bad(format!(
                    "dimension group: not a dimension at +{}",
                    reader.p
                )));
            }
            reader.st.sk.set_dimlast(i.checked_add(1) == Some(found_));
            let start = reader.p;
            let res = reader.ptr(None);
            reader.st.sk.set_dimlast(false);
            let dimension = res?;
            walked.offsets.extend(offset_dimension(&dimension));
            walked
                .dimensions
                .extend(reader.dimension(start, &dimension));
            ndims = at_off(ndims, 1, "dimension count overflow")?;
        }
    }
    Ok(ndims)
}

fn okat(r: &Reader<'_>, q: usize) -> Res<bool> {
    let nd = r.pu16(q)?;
    let w_at = at_off(q, 2, "ocat offset")?;
    if nd != 0 {
        let w = r.pu16(w_at)?;
        // A dimension, or a relation (eight zero bytes and i32 `-1`).
        return Ok(tagword(w) || (r.zeros(w_at, 8) && off(q, 10).is_some_and(|p| r.ffs(p, 4))));
    }
    Ok(r.zeros(w_at, 4))
}

fn isdim(r: &Reader<'_>, q: usize) -> Res<bool> {
    Ok(class_name_at(r, q)?
        .is_some_and(|nm| nm.starts_with("sg") && (nm.ends_with("Dist") || nm.ends_with("Dim"))))
}

fn ishandle(r: &Reader<'_>) -> Res<bool> {
    Ok(class_name_at(r, r.p)?.is_some_and(|class| class.ends_with("Handle")))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Rel {
    Obj,
    Core,
    /// A polygon or a pattern.
    Group(WalkedEntry),
}

const RELATION_EXTRA_ZEROS: usize = 8;

/// Where the flag of a relation stands after the start of its type.
const ROW_FLAG: usize = relation_head_10000::ROW_FLAG - relation_head_10000::RELATION_TYPE;

fn core(r: &mut Reader<'_>, gi: usize) -> Res<WalkedRow> {
    r.expect_zeros(8, &format!("relation zeros (group {gi})"))?;
    let extra = r.zero_run(r.p, RELATION_EXTRA_ZEROS);
    if extra != 0 && off(r.p, extra).is_some_and(|p| r.ffs(p, 4)) {
        r.skip(extra);
    }
    if r.u32()? != 0xffff_ffff {
        return Err(bad("relation -1"));
    }
    let ver = ver_or(r, 0);
    let (at, index);
    if before_named_string(r) {
        // Before 10000 the zero run is 14 bytes, no flag word leads the type, and the u16 before
        // the last word is a u32.
        r.expect_zeros(relation_head::ZEROS_VALUE.len(), "relation 14 zero")?;
        at = r.p;
        r.u32()?;
        r.u32()?;
        r.u32()?;
        index = r.u32()?;
    } else {
        let (l, l3, l2): (usize, usize, usize) = if ver >= 18000 {
            (17, 14, 15)
        } else {
            (16, 13, 14)
        };
        let flagged =
            l == 17 && r.zeros(r.p, l3) && off(r.p, l3).is_some_and(|p| r.byte(p).ok() == Some(1));
        if !(r.zeros(r.p, l2) || flagged)
            || !off(r.p, l2).is_some_and(|p| r.eq(p, &[0, 0]) || r.eq(p, &[1, 0]))
        {
            return Err(bad("relation 16 zero"));
        }
        r.skip(l);
        at = r.p;
        r.u32()?;
        r.u32()?;
        r.u16()?;
        index = r.u32()?;
    }
    // The word after the type is the operand count and the flag of the row.
    let applied = r.pu16(at_off(at, ROW_FLAG, "row flag")?)? == 0;
    let cells = r.p;
    let mut operands = Vec::new();
    while ishandle(r)? {
        let handle = r.ptr(None)?;
        let class = handle.class().unwrap_or_default().to_owned();
        operands.push((class, handle_slot(&handle)));
    }
    let ops = operands.len();
    let small = |at: usize| r.pu16(at).is_ok_and(|w| w <= HELPER_WORD_MAX);
    let helper_lead = [0_usize, 2].into_iter().find(|&lead| {
        r.zeros(r.p, lead)
            && off(r.p, lead).is_some_and(small)
            && r.p
                .checked_add(lead)
                .and_then(|p| p.checked_add(2))
                .is_some_and(small)
            && r.p
                .checked_add(lead)
                .and_then(|p| p.checked_add(4))
                .is_some_and(|p| isclass(r, p, &["suObArray"]).unwrap_or(false))
    });
    if let Some(lead) = helper_lead {
        // Helper data after the operands (a spline's dimension): an optional u16 `0`, two small
        // u16 and a suObArray (a sgDimEntityHelpData_c and a null, in either order).
        r.skip(at_off(lead, 4, "helper skip")?);
        r.ptr(None)?;
        if r.pu16(r.p).is_ok_and(|w| w <= HELPER_WORD_MAX)
            && off(r.p, 2).is_some_and(|p| r.pu16(p).is_ok_and(|w| w <= HELPER_WORD_MAX))
            && off(r.p, 4)
                .is_some_and(|p| isclass(r, p, &["sgDimEntityHelpData_c"]).unwrap_or(false))
        {
            // A second helper: two small u16 (the first can be `0`) and a sgDimEntityHelpData_c
            // written directly.
            r.skip(4);
            r.ptr(None)?;
        }
    }
    if (r.zeros(r.p, 6)
        || (r.zeros(r.p, 4) && off(r.p, 4).is_some_and(|p| helper_word(r, p)))
        || (0..4).all(|i| {
            2_usize
                .checked_mul(i)
                .and_then(|d| r.p.checked_add(d))
                .is_some_and(|p| r.pu16(p).is_ok_and(|w| w <= HELPER_WORD_MAX))
        }))
        && off(r.p, 8).is_some_and(|p| r.ffs(p, 8))
        && off(r.p, 16).is_some_and(|p| r.zeros(p, 24))
    {
        r.skip(40);
        if ver >= 19000 && r.ffs(r.p, 4) {
            r.skip(4);
        }
    } else if r.ffs(r.p, 8) && off(r.p, 8).is_some_and(|p| r.zeros(p, 24)) {
        // After a surface operand's helper data: the eight `ff` bytes and 24 zero bytes only.
        r.skip(32);
    } else if ops == 3 {
        r.expect_zeros(6, "relation 3-operand 6 zero")?;
    }
    Ok(WalkedRow {
        at,
        cells,
        place: None,
        applied,
        index,
        operands,
    })
}

const HELPER_WORD_MAX: u16 = 16;

pub(crate) fn helper_word(r: &Reader<'_>, at: usize) -> bool {
    let small = |k: u16| (1..=HELPER_WORD_MAX).contains(&k);
    r.pu16(at).is_ok_and(small) && off(at, 2).is_some_and(|p| r.pu16(p).is_ok_and(small))
}

fn polygon_h(r: &mut Reader<'_>) -> Res<Ptr> {
    let x = r.ptr(None)?;
    if !is_placeholder(&x) {
        return Ok(x);
    }
    if !handle_word(r) && r.pu32(r.p).is_ok_and(|word| word == PLACEHOLDER_WORD) {
        // A polygon's placeholder handle writes the u32 after its i32 in every save version, so in a
        // file below `swVersion` 7000 the handle's six bytes end before that word and no zero bytes
        // follow it.
        r.u32()?;
        return Ok(x);
    }
    r.expect_zeros(4, "polygon placeholder u32 0")?;
    Ok(x)
}

/// The slot of the record that the handle `handle` names; `None` for a placeholder.
fn handle_slot(handle: &Ptr) -> Option<u16> {
    let slot = handle.value().and_then(V::as_int)?;
    u16::try_from(slot).ok().filter(|_| !is_placeholder(handle))
}

/// The identifier of a group entry; `None` for the i32 `-1` of a placeholder.
fn entry_id(r: &mut Reader<'_>) -> Res<Option<u32>> {
    let id = r.u32()?;
    Ok((id != u32::MAX).then_some(id))
}

pub(crate) fn polygon(r: &mut Reader<'_>, gi: usize) -> Res<(usize, Rel)> {
    let id = entry_id(r)?;
    r.u32()?;
    r.skip(6);
    let ordinal = r.u16()?;
    r.skip(2);
    let instances = r.u16()?;
    r.u16()?;
    let at = [r.f64()?, r.f64()?];
    r.f64()?;
    polygon_h(r)?;
    polygon_h(r)?;
    r.u16()?;
    let circle = polygon_h(r)?;
    r.u32()?;
    let last = polygon_h(r)?;
    let (circle, center) = (handle_slot(&circle), handle_slot(&last));
    if is_placeholder(&last) && r.eq(r.p, &[0, 0]) {
        r.skip(2);
    } else {
        r.expect_bytes(&[1, 0], "polygon u16 1")?;
    }
    r.expect_zeros(4, "polygon u32 0")?;
    let w = r.pu16(r.p)?;
    if tagword(w) {
        let start = r.p;
        let d = r.ptr(None)?;
        if d.obj_class().is_none_or(|c| !c.ends_with("PattCntDim")) {
            return Err(bad("pattern: not a count dimension"));
        }
        let form = WalkedForm::Circular {
            ordinal,
            instances,
            center,
            at,
        };
        let count = r.parameter_name(start, "moIntegerParameter_c");
        return Ok((gi, Rel::Group(WalkedEntry { id, count, form })));
    }
    r.expect_bytes(&[0, 0], "polygon u16 0")?;
    let form = WalkedForm::Polygon {
        ordinal,
        sides: instances,
        circle,
        center,
        at,
    };
    let count = None;
    Ok((gi, Rel::Group(WalkedEntry { id, count, form })))
}

/// The bytes before a linear pattern's directions at the reader's position: u32 `1` (or u16
/// `1` twice), or u16 `0` and u32 `1`, then the first direction's object.
fn pattern_directions_lead(r: &Reader<'_>) -> Option<usize> {
    if (r.eq(r.p, &[1, 0, 0, 0]) || r.eq(r.p, &[1, 0, 1, 0]))
        && off(r.p, 4).is_some_and(|p| objat(r, p))
    {
        return Some(4);
    }
    (r.zeros(r.p, 2)
        && off(r.p, 2).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
        && off(r.p, 6).is_some_and(|p| objat(r, p)))
    .then_some(6)
}

/// `linpatt` (inside `sketch`).
fn linpatt(r: &mut Reader<'_>, gi: usize) -> Res<(usize, Rel)> {
    let id = entry_id(r)?;
    r.u32()?;
    r.skip(6);
    let instances = [r.u16()?, r.u16()?];
    r.skip(4);
    let ordinals = [r.u16()?, r.u16()?];
    let direction = [r.f64()?, r.f64()?];
    r.f64()?;
    let mut line = None;
    for _ in 0..2 {
        let h = r.ptr(None)?;
        if is_placeholder(&h) {
            r.expect_zeros(4, "linear pattern u32 0")?;
        } else if h.class() == Some("sgLineHandle") {
            line = line.or_else(|| handle_slot(&h));
        }
    }
    r.u16()?;
    if let Some(lead) = pattern_directions_lead(r) {
        r.skip(lead);
        for di in 0..2 {
            let outer = r.st.sk.pattern_direction();
            r.st.sk.set_pattern_direction(true);
            let direction = r.ptr(None);
            r.st.sk.set_pattern_direction(outer);
            direction?;
            let window_at =
                r.p.checked_add(r.zero_run(r.p, 120))
                    .ok_or_else(|| bad("pattern direction window"))?;
            let window = r.slice(window_at, 60);
            if window.windows(4).any(|w| w == [0xc7, 0xcf, 0xff, 0xff]) {
                refblock(r)?;
            }
            if r.zeros(r.p, 8) && off(r.p, 8).is_some_and(|p| !r.zeros(p, 8)) {
                r.skip(8);
            } else {
                r.expect_zeros(4, "pattern direction u32 0")?;
            }
            for _ in 0..7 {
                r.f64()?;
            }
            if r.eq(r.p, &[0, 0, 1, 0])
                && off(r.p, 4)
                    .is_some_and(|p| isclass(r, p, &["moContextChainComponent_c"]).unwrap_or(false))
            {
                // An in-context direction: zero values, the context component
                // and its handle block, then the direction's values.
                refblock(r)?;
                if r.zeros(r.p, 8) && off(r.p, 8).is_some_and(|p| !r.zeros(p, 8)) {
                    r.skip(8);
                } else {
                    r.expect_zeros(4, "pattern direction context u32 0")?;
                }
                for _ in 0..7 {
                    r.f64()?;
                }
            }
            if di == 0
                && r.byte(r.p)? == 0
                && off(r.p, 1).is_some_and(|p| {
                    isclass(r, p, &["moLineRef_w", "moSketchExtRef_w", "moEdgeRef_w"])
                        .unwrap_or(false)
                })
            {
                r.skip(1);
                continue;
            }
            break;
        }
        let zz = [7_usize, 3, 1]
            .into_iter()
            .find(|&z| r.zeros(r.p, z) && off(r.p, z).is_some_and(|p| objat(r, p)));
        if let Some(zz) = zz {
            r.skip(zz);
        } else if r.zeros(r.p, 3) && off(r.p, 11).is_some_and(|p| r.eq(p, &[1, 0])) {
            // One zero byte, then a null count dimension, the spacing and u16 1.
            r.skip(1);
        } else {
            return Err(bad(format!(
                "pattern direction: no zero run to skip at +{}",
                r.p
            )));
        }
    } else if r.slice(r.p, 4).iter().all(|&flag| flag <= 1)
        && off(r.p, 4).is_some_and(|p| r.zeros(p, 4))
    {
        // Flag bytes and u32 `0`.
        r.skip(8);
    } else {
        r.expect_zeros(8, "linear pattern 8 zero")?;
    }
    let start = r.p;
    let x = r.ptr(None)?;
    if !(x.is_null() || x.obj_class().is_some_and(|c| c.ends_with("PattCntDim"))) {
        return Err(bad("linear pattern: not a count dimension"));
    }
    let count = r.parameter_name(start, "moIntegerParameter_c");
    let pitch = r.f64()?;
    if !pattern_relations_follow(r) && r.u16()? > 1 {
        return Err(bad("linear pattern flag"));
    }
    let form = WalkedForm::Linear {
        ordinals,
        instances,
        direction,
        line,
        pitch,
    };
    Ok((gi, Rel::Group(WalkedEntry { id, count, form })))
}

fn islinpatt(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if reader.zeros(at, 8) {
        return Ok(false);
    }
    let n1 = reader.pu16(at_off(at, 14, "linpatt n1")?)?;
    let n2 = reader.pu16(at_off(at, 16, "linpatt n2")?)?;
    let first = reader.pu16(at_off(at, 18, "linpatt first")?)?;
    let class = reader.pu16(at_off(at, 20, "linpatt class")?)?;
    if (n1, n2) != (first, class) || n1 == 0 {
        return Ok(false);
    }
    let d0 = reader.pf64(at_off(at, 26, "linpatt d0")?)?;
    let d1 = reader.pf64(at_off(at, 34, "linpatt d1")?)?;
    let d2 = reader.pf64(at_off(at, 42, "linpatt d2")?)?;
    let span = d0 * d0 + d1 * d1 + d2 * d2;
    if (span - 1.0).abs() > UNIT_VECTOR_TOLERANCE {
        return Ok(false);
    }
    let word = reader.pu16(at_off(at, 50, "linpatt word")?)?;
    Ok(tagword(word))
}

fn ispoly(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if reader.zeros(at, 8) {
        return Ok(false);
    }
    let mut count_ = reader.pu32(at_off(at, 4, "poly count")?)?;
    let first_at = at_off(at, 18, "poly first")?;
    if reader.ffs(at, 4) && count_ == 1 {
        count_ = u32::from(reader.pu16(first_at)?);
    }
    // The u16 pair repeats a count, not always n (a circular pattern's: 3
    // with 8 instances, 15 with 30).
    let first = reader.pu16(first_at)?;
    let second = reader.pu16(at_off(at, 20, "poly second")?)?;
    let placeholder = reader.ffs(at, 4) && count_ == 0;
    if !((0 < count_ && count_ < 1000) || placeholder)
        || first != second
        || !(0 < first && first < 1000)
    {
        return Ok(false);
    }
    let word = reader.pu16(at_off(at, 46, "poly word")?)?;
    Ok(tagword(word))
}

/// A chain list with no group count writes 14 zero bytes before its first
/// chain in a part of `swVersion` 10000 (EV-51).
const OFFSET_CHAIN_LEAD_ZEROS: usize = 14;
const OFFSET_CHAIN_MAX_IDS: u32 = 64;

/// The 14 zero bytes before the first chain, when a chain count follows them.
pub(crate) fn skip_offset_chain_lead(reader: &mut Reader<'_>) {
    if reader.zeros(reader.p, OFFSET_CHAIN_LEAD_ZEROS)
        && off(reader.p, OFFSET_CHAIN_LEAD_ZEROS).is_some_and(|p| {
            reader
                .pu32(p)
                .is_ok_and(|first| (1..=OFFSET_CHAIN_MAX_IDS).contains(&first))
        })
    {
        reader.skip(OFFSET_CHAIN_LEAD_ZEROS);
    }
}

/// The bytes before the next sketch record after a text record: u32 `0`, a
/// u32, u16 `0` and two u32.
const TEXT_RECORD_GAP: usize = 18;

/// The largest u16 after u16 `0` in the twelve bytes before a sketch's next line record.
const LINE_LEAD_WORD_MAX: u8 = 4;
const LINE_PREFIX_REACH: usize = 48;
const THREE_D_LINE_PREFIX_REACH: usize = 64;
const FIRST_RECORD_PREFIX: usize = 16;

const RELATION_GROUPS: usize = 16;

const SETTINGS_ZERO_LEAD: usize = 32;

/// The bytes of a sketch's head before its first record: a u32 count, u16 `0`, a u16, u16 `0`
/// and a u32.
const SKETCH_HEAD: usize = 14;

fn worded_sketch_head(reader: &Reader<'_>) -> bool {
    off(reader.p, SKETCH_HEAD).is_some_and(|p| !isattr(reader, p))
        && off(reader.p, 4 + SKETCH_HEAD).is_some_and(|p| isattr(reader, p))
}

/// The head of a sketch: the point count *N*, the second word (`0`, or `1` in
/// some parts of `swVersion` 10000; EV-52), a u16, two zero bytes and the
/// u32 *K*.
/// A u32 follows the record count when [`worded_sketch_head`] holds.
pub(crate) fn sketch_head(reader: &mut Reader<'_>) -> Res<(u32, u32)> {
    let worded = worded_sketch_head(reader);
    let big_n = reader.u32()?;
    if worded {
        // A u32 after the record count; the head's last u32 then stands in place of the u32
        // after the records.
        reader.u32()?;
    }
    if reader.u16()? > 1 {
        return Err(bad("sketch head word"));
    }
    reader.u16()?;
    reader.expect_bytes(&[0, 0], "")?;
    let big_k = reader.u32()?;
    Ok((big_n, big_k))
}

/// The offset dimension that `dimension` is.
fn offset_dimension(dimension: &Ptr) -> Option<WalkedOffset> {
    let sketch = match dimension.obj_class()? {
        "sgOffsetDim" => false,
        "sgSkOffsetDim" => true,
        _ => return None,
    };
    let Some(V::Ptr(parameter)) = dimension.value() else {
        return None;
    };
    let parameter = parameter.value()?;
    let V::Str(name) = parameter.get("name") else {
        return None;
    };
    let operand = parameter.get("ops").as_list().and_then(<[V]>::first);
    let operand = operand.and_then(V::as_int);
    Some(WalkedOffset {
        name: name.clone(),
        sketch,
        applied: applied(parameter),
        operand: operand.and_then(|operand| u16::try_from(operand).ok()),
    })
}

/// What the curve record `read` states. An arc of a spatial sketch names a fourth point, in the
/// place where a planar ellipse names one.
fn curve_kind(read: &V, spatial: bool) -> WalkedRecordKind {
    let holds = |key: &str| !matches!(read.get(key), V::None);
    if holds("arc") || spatial && holds("ell") {
        WalkedRecordKind::Arc
    } else if holds("ell") {
        WalkedRecordKind::Ellipse
    } else if holds("spline") || holds("fit") || holds("style") {
        WalkedRecordKind::Spline
    } else if holds("parabola") {
        WalkedRecordKind::Parabola
    } else if read.get("b") == &V::Int(0) {
        WalkedRecordKind::Line
    } else {
        WalkedRecordKind::Other
    }
}

pub(crate) fn sketch(reader: &mut Reader<'_>) -> Res<V> {
    reader.st.sk.set_pgmdone(false);
    let worded = worded_sketch_head(reader);
    let (big_n, big_k) = sketch_head(reader)?;
    let spatial = reader.stands_in("mo3DProfileFeature_c");
    let mut walked = WalkedSketch {
        origin: reader.stands_in("moOriginProfileFeature_c"),
        at: reader.object_start(),
        ..WalkedSketch::default()
    };
    for counted in 0..big_n {
        walked.records.push((reader.p, WalkedRecordKind::Point));
        record(reader)?;
        if counted.checked_add(1_u32).is_some_and(|next| next < big_n) {
            skip_record_gap(reader);
        }
    }
    if !worded {
        reader.u32()?;
    }
    let mut lines: Vec<V> = Vec::new();
    loop {
        if isattr(reader, reader.p) {
            let at = reader.p;
            let kind = if listed_point_follows(reader)? {
                record(reader)?;
                WalkedRecordKind::Point
            } else {
                let read = line(reader)?;
                let kind = curve_kind(&read, spatial);
                lines.push(read);
                kind
            };
            walked.records.push((at, kind));
            continue;
        }
        if reader.eq(reader.p, &[0, 0])
            && off(reader.p, 4).is_some_and(|p| reader.eq(p, &[0, 0]))
            && off(reader.p, 7).is_some_and(|p| reader.byte(p).ok() == Some(0))
            && off(reader.p, 16).is_some_and(|p| isattr(reader, p))
        {
            reader.pu16(at_off(reader.p, 2, "sketch gap word")?)?;
            reader.skip(4);
            continue;
        }
        if reader.eq(reader.p, &[0, 0])
            && off(reader.p, 2)
                .is_some_and(|p| reader.byte(p).is_ok_and(|b| b <= LINE_LEAD_WORD_MAX))
            && off(reader.p, 3).is_some_and(|p| reader.byte(p).ok() == Some(0))
            && off(reader.p, 12).is_some_and(|p| isattr(reader, p))
        {
            reader.pu32(at_off(reader.p, 4, "sketch lead u32 1")?)?;
            reader.pu32(at_off(reader.p, 8, "sketch lead u32 2")?)?;
            reader.skip(12);
            continue;
        }
        if reader.eq(reader.p, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0])
            && off(reader.p, 12).is_some_and(|p| reader.eq(p, &[0, 0]))
            && off(reader.p, 20).is_some_and(|p| reader.eq(p, &[1, 0, 0, 0]))
            && off(reader.p, 24).is_some_and(|p| isattr(reader, p))
        {
            reader.pu32(at_off(reader.p, 16, "sketch lead u32")?)?;
            reader.skip(24);
            continue;
        }
        if reader.eq(reader.p, &[0, 0]) && off(reader.p, 2).is_some_and(|p| isattr(reader, p)) {
            reader.skip(2);
            continue;
        }
        if reader.zeros(reader.p, 4)
            && off(reader.p, 4)
                .is_some_and(|p| reader.pu32(p).is_ok_and(|w| (1..0x10000).contains(&w)))
            && off(reader.p, 8).is_some_and(|p| reader.zeros(p, 2))
            && off(reader.p, TEXT_RECORD_GAP).is_some_and(|p| isattr(reader, p))
        {
            reader.skip(TEXT_RECORD_GAP);
            continue;
        }
        let u = reader.pu32(reader.p)?;
        if 0 < u && u < 0x10000 && off(reader.p, 4).is_some_and(|p| isattr(reader, p)) {
            reader.skip(4);
            continue;
        }
        if u == 0
            && off(reader.p, 4)
                .is_some_and(|p| reader.pu32(p).is_ok_and(|w| (1..0x10000).contains(&w)))
            && off(reader.p, 8).is_some_and(|p| isattr(reader, p))
        {
            reader.skip(8);
            continue;
        }
        let reach = if lines.is_empty() && reader.st.sk.three_d() {
            THREE_D_LINE_PREFIX_REACH
        } else {
            LINE_PREFIX_REACH
        };
        if let Some(gap) = (2..reach).step_by(2).find(|&gap| {
            off(reader.p, gap).is_some_and(|p| isattr(reader, p))
                && (0..gap).step_by(2).all(|i| {
                    off(reader.p, i).is_some_and(|p| {
                        reader
                            .pu16(p)
                            .is_ok_and(|w| !tagword(w) || w == CLASS_TAG_BIT)
                    })
                })
        }) {
            if !lines.is_empty() || gap >= FIRST_RECORD_PREFIX {
                reader.skip(gap);
                continue;
            }
        }
        break;
    }
    let zeros_ = list_trailer(reader, &lines)?;
    reader.skip(zeros_);
    let mut rels: Vec<(usize, Rel)> = Vec::new();
    let ndims = dimension_groups(reader, &mut walked)?;
    for gi in 0..RELATION_GROUPS {
        let word = reader.pu16(reader.p)?;
        if gi >= 1 && tagword(word) {
            break;
        }
        let found_ = reader.u16()?;
        for position in 0..usize::from(found_) {
            let w0 = reader.pu16(reader.p)?;
            if reader.ffs(reader.p, 4) && ispoly(reader, reader.p)? {
                rels.push(polygon(reader, gi)?);
                continue;
            }
            if reader.ffs(reader.p, 4) && islinpatt(reader, reader.p)? {
                rels.push(linpatt(reader, gi)?);
                continue;
            }
            if tagword(w0) {
                let start = reader.p;
                let object = reader.ptr(None)?;
                walked.offsets.extend(offset_dimension(&object));
                walked.dimensions.extend(reader.dimension(start, &object));
                rels.push((gi, Rel::Obj));
                continue;
            }
            if ispoly(reader, reader.p)? {
                rels.push(polygon(reader, gi)?);
                continue;
            }
            if islinpatt(reader, reader.p)? {
                rels.push(linpatt(reader, gi)?);
                continue;
            }
            walked.rows.push(WalkedRow {
                place: Some((gi, position)),
                ..core(reader, gi)?
            });
            rels.push((gi, Rel::Core));
        }
        let entries = rels.iter().filter_map(|(group, relation)| match relation {
            Rel::Group(entry) if *group == gi => Some(entry.clone()),
            _ => None,
        });
        let entries = entries.collect::<Vec<_>>();
        if !entries.is_empty() {
            let mask = reader.u16()?;
            if mask > 4096 {
                return Err(bad("polygon relation count"));
            }
            let mut members = Vec::new();
            for _ in 0..mask {
                let row = core(reader, gi)?;
                rels.push((gi, Rel::Core));
                let entry_at = at_off(reader.p, group_member::ENTRY, "group member entry")?;
                let first_at = at_off(
                    reader.p,
                    group_member::FIRST_STEPS,
                    "group member first steps",
                )?;
                let second_at = at_off(
                    reader.p,
                    group_member::SECOND_STEPS,
                    "group member second steps",
                )?;
                members.push(WalkedMember {
                    row,
                    entry: reader.pu16(entry_at)?,
                    steps: [reader.pu16(first_at)?, reader.pu16(second_at)?],
                });
                reader.skip(20);
            }
            walked.groups.push(WalkedGroup { entries, members });
        }
    }
    while reader.eq(reader.p, &[0, 0]) {
        reader.skip(2);
    }
    reader.ptr(None)?;
    tail_displays(reader)?;
    if let Some(at) = reader.p.checked_add(10) {
        if reader.zeros(reader.p, 8)
            && off(reader.p, 8).is_some_and(|p| reader.eq(p, &[1, 0]))
            && off(at, 8).is_some_and(|end| end <= reader.len())
        {
            let class_ = usize::try_from(reader.pu32(at)?)
                .map_err(|_| bad("sketch table count exceeds address space"))?;
            if 0 < class_
                && class_ < 256
                && 4_usize
                    .checked_mul(class_)
                    .and_then(|bytes| at.checked_add(bytes)?.checked_add(8))
                    .is_some_and(|end| end <= reader.len())
            {
                let mut ok = true;
                for i in 0..class_ {
                    let elem_at = 4_usize
                        .checked_mul(i)
                        .and_then(|off| at.checked_add(4)?.checked_add(off))
                        .ok_or_else(|| bad("sketch table element"))?;
                    let x_value = reader.pu32(elem_at)?;
                    if !(0 < x_value && x_value < 1_000_000) {
                        ok = false;
                    }
                }
                let first_at = 4_usize
                    .checked_mul(class_)
                    .and_then(|off| at.checked_add(4)?.checked_add(off))
                    .ok_or_else(|| bad("sketch table first"))?;
                let first = usize::try_from(reader.pu32(first_at)?)
                    .map_err(|_| bad("sketch table end exceeds address space"))?;
                if ok && (first == 0 || first == 1 || first == class_) {
                    reader.skip(2);
                }
            }
        }
    }
    if off(reader.p, 12).is_some_and(|end| end <= reader.len())
        && reader.zeros(reader.p, 4)
        && off(reader.p, 4).is_some_and(|p| reader.pu16(p).ok() == Some(0))
    {
        let n0 = reader.pu16(at_off(reader.p, 6, "sketch n0")?)?;
        let class_ = reader.pu32(at_off(reader.p, 8, "sketch class")?)?;
        if 0 < n0 && n0 <= 256 && class_ > 0xffff {
            // The same 52-byte tail before a group header: n0 is the shifted n, and the group data's class
            // tag read as a chain count is not a count.
            reader.skip(2);
        }
    }
    if !reader.zeros(reader.p, 4) {
        if let Some(back) = reader.p.checked_sub(2) {
            if reader.zeros(back, 4)
                && off(reader.p, 2).is_some_and(|p| {
                    reader
                        .pu16(p)
                        .is_ok_and(|n| (1..=FAV_SETTINGS_GROUPS).contains(&n))
                })
                && off(reader.p, 6).is_some_and(|p| {
                    reader
                        .pf64(p)
                        .is_ok_and(|v| v != 0.0 && v.abs() < GROUP_TOLERANCE_MAX)
                })
            {
                // The last display object's tail ends two bytes earlier: u32 `0`, a group count and the
                // first group's tolerance stand there.
                reader.p = back;
            }
        }
    }
    reader.expect_zeros(4, "settings u32 0")?;
    let count_ = reader.u16()?;
    let mut found_ = u32::from(reader.u16()?);
    if count_ > 256 || found_ > 4096 {
        return Err(bad("in-context block counts"));
    }
    for g in 0..count_ {
        found_ = ingroup(reader, found_)?;
        if g.checked_add(1) == Some(count_) && found_ != 0 && chains(reader)? != 0 {
            return Err(bad(format!("group count at +{}", reader.p)));
        }
    }
    let mut after_chains = false;
    if count_ == 0 && found_ != 0 && handle_chain_at(reader, reader.p) {
        handle_chains(reader, found_)?;
        after_chains = true;
    } else if count_ == 0 && found_ != 0 {
        skip_offset_chain_lead(reader);
        if chains(reader)? != 0 {
            return Err(bad(format!("chain list end at +{}", reader.p)));
        }
    }
    if found_ == 0
        && reader.pu16(reader.p).is_ok_and(|n| n != 0)
        && off(reader.p, 2).is_some_and(|p| handle_chain_at(reader, p))
    {
        // A u16 count of handle chains after the in-context groups.
        let n = reader.u16()?;
        handle_chains(reader, u32::from(n))?;
        after_chains = true;
    }
    let mut bent = false;
    if reader.st.sk.pgmdone() {
        reader.st.sk.set_pgmdone(false);
    } else if reader.eq(reader.p, &[2, 0])
        && off(reader.p, 2).is_some_and(|p| offset_chain_at(reader, p).unwrap_or(false))
    {
        // u16 `2` and a chain that carries offset profile data.
        reader.skip(2);
        chains(reader)?;
        reader.st.sk.set_pgmdone(false);
    } else {
        face_words(reader, after_chains, &mut bent)?;
        if (!off(reader.p, 78).is_some_and(|p| reader.eq(p, &STRING_MARKER))
            || reader.zeros(reader.p, 4))
            && !settings_zeros_behind(reader)
        {
            reader.expect_zeros(4, "settings u32 0 b")?;
        }
        let word = reader.pu16(at_off(reader.p, 4, "sketch pgm profile word")?)?;
        if reader.eq(reader.p, &[0, 0, 2, 0])
            && (tagword(word)
                || off(reader.p, 4)
                    .is_some_and(|p| isclass(reader, p, &["sgPGMProfileData_c"]).unwrap_or(false)))
        {
            reader.skip(4);
            reader.ptr(Some(&["sgPGMProfileData_c"]))?;
        } else if let Some(at) = (0..PROFILE_DATA_REACH).find(|&k| {
            off(reader.p, k).is_some_and(|p| {
                reader.eq(p, &[2, 0])
                    && off(p, 2).is_some_and(|q| {
                        isclass(reader, q, &["sgPGMProfileData_c"]).unwrap_or(false)
                    })
            }) && reader
                .slice(reader.p, k)
                .iter()
                .filter(|&&b| b != 0)
                .count()
                <= PROFILE_DATA_VALUE_BYTES
        }) {
            // Zero bytes and a value before u16 `2` and the profile data.
            reader.skip(at_off(at, 2, "profile data skip")?);
            reader.ptr(Some(&["sgPGMProfileData_c"]))?;
        }
    }
    // They stand after the profile data too.
    let after_bend = face_words(reader, false, &mut bent)?;
    if after_bend {
        reader.expect_zeros(4, "settings u32 0 after bend lines")?;
    }

    let length = settings_block_length(reader);
    reader.skip(length);
    reader.cstring()?;
    reader.skip(42);
    reader.u32()?;
    reader.u32()?;
    let found_ = reader.u32()?;
    if found_ > 4096 {
        return Err(bad("settings list count"));
    }
    for _ in 0..found_ {
        reader.ptr(None)?;
    }
    let words = SETTINGS_WORD_LEADS.into_iter().find_map(|lead| {
        let n = usize::try_from(reader.pu32(reader.p.checked_add(lead)?).ok()?).ok()?;
        let tail = reader
            .p
            .checked_add(lead)?
            .checked_add(4)?
            .checked_add(8_usize.checked_mul(n)?)?;
        let trail = SETTINGS_WORD_TRAILS
            .into_iter()
            .find(|&t| reader.zeros(tail, t) && off(tail, t).is_some_and(|p| objat(reader, p)))?;
        let total = tail.checked_add(trail)?.checked_sub(reader.p)?;
        ((1..=SETTINGS_WORD_PAIRS).contains(&n) && reader.zeros(reader.p, lead)).then_some(total)
    });
    if let Some(len) = words.filter(|_| !reader.zeros(reader.p, 24)) {
        // Zero bytes, a u32 count, that many pairs of u32 and zero bytes in place of the 24 zero
        // bytes.
        reader.skip(len);
    } else {
        reader.expect_zeros(24, "settings 24 zero")?;
    }
    let kind = region_tail(reader)?;
    reader.sketches.push(walked);
    Ok(V::map([
        ("N", V::from(big_n)),
        ("K", V::from(big_k)),
        (
            "lines",
            V::Int(i64::try_from(lines.len()).map_err(|_| bad("line count exceeds i64"))?),
        ),
        (
            "dims",
            V::Int(i64::try_from(ndims).map_err(|_| bad("dimension count exceeds i64"))?),
        ),
        (
            "rels",
            V::Int(i64::try_from(rels.len()).map_err(|_| bad("relation count exceeds i64"))?),
        ),
        ("plane", kind.get("plane").clone()),
    ]))
}

/// A sketch tail's references: a u16 count and the references, then, when
/// the count is non-zero, u32 `4`, `16`, `1`, a u32 count and the identifiers.
fn tail_references(reader: &mut Reader<'_>) -> Res<u16> {
    let class = reader.u16()?;
    for _ in 0..class {
        reader.ptr(None)?;
    }
    if class != 0 {
        let first = reader.u32()?;
        let second = reader.u32()?;
        let distance = reader.u32()?;
        if [first, second, distance] != [4, 16, 1] {
            return Err(bad("sketch tail 4 16 1"));
        }
        let count_ = reader.u32()?;
        for _ in 0..count_ {
            reader.u32()?;
        }
    }
    Ok(class)
}

const SLOT_MAP_LEADS: [usize; 2] = [18, 16];

const TAIL_ENTRY_LEAD: usize = 14;

const TAIL_ENTRY_MAX: u32 = 64;

/// The end of a sketch tail's non-empty entry list, when a slot map follows it. Each entry is two
/// u32, a u32 pair count and the u32 pairs, 8 zero bytes, 8 `ff` bytes, 4 zero bytes, an f64 and
/// u16 `0`.
fn tail_entries_end(r: &Reader<'_>) -> Option<usize> {
    if !r.zeros(r.p, TAIL_ENTRY_LEAD) {
        return None;
    }
    let mut at = r.p.checked_add(TAIL_ENTRY_LEAD)?;
    let count = r
        .pu32(at)
        .ok()
        .filter(|n| (1..=TAIL_ENTRY_MAX).contains(n))?;
    at = at.checked_add(4)?;
    for _ in 0..count {
        let pairs = r
            .pu32(at.checked_add(8)?)
            .ok()
            .filter(|&n| n <= TAIL_ENTRY_MAX)?;
        at = at
            .checked_add(12)?
            .checked_add(usize::try_from(pairs).ok()?.checked_mul(8)?)?;
        if !(r.zeros(at, 8)
            && off(at, 8).is_some_and(|p| r.ffs(p, 8))
            && off(at, 16).is_some_and(|p| r.zeros(p, 4))
            && off(at, 28).is_some_and(|p| r.zeros(p, 2)))
        {
            return None;
        }
        at = at.checked_add(30)?;
    }
    (off(at, 4).is_some_and(|p| r.pu32(p).is_ok_and(|n| n != 0))
        && off(at, 12).is_some_and(|p| objat(r, p)))
    .then_some(at)
}

const SLOT_MAP_KEYS: u32 = 4096;

fn slot_map_follows(reader: &Reader<'_>) -> bool {
    reader
        .pu32(reader.p)
        .is_ok_and(|nxt| 0 < nxt && nxt < SLOT_MAP_KEYS)
        && off(reader.p, 4).is_some_and(|p| reader.pu32(p).is_ok_and(|cnt| 0 < cnt))
        && off(reader.p, 12).is_some_and(|p| objat(reader, p))
}

/// The end of a sketch: the pointer to its second region list and its tail.
///
/// A sketch whose second region list is null writes no pointer the tail shows, so the tail reads
/// the same bytes from the pointer's own position. The decoder reads the tail there where that
/// position does not read as the tail.
fn region_tail(reader: &mut Reader<'_>) -> Res<V> {
    if !block_map_follows(reader)? {
        let with_pointer = reader.attempt(|reader| {
            reader.ptr(None)?;
            sktail(reader)
        })?;
        let first = match with_pointer {
            Ok(kind) => return Ok(kind),
            Err(first) => first,
        };
        let kind = sktail(reader).map_err(|_| first)?;
        reader.layout_assumptions.push(
            "sketch tail: assume the slot map follows the null region-list pointer".to_owned(),
        );
        return Ok(kind);
    }
    sktail(reader)
}

/// How far the i32 `-12345` run of a relation dimension's handle can stand after the end of
/// the sketch it holds.
const RELATION_WORDS_REACH: usize = 160;
const RELATION_WORD_BYTES: usize = 8;

/// The i32 `-1` and the u32 `0` that can stand before the i32 `-12345` run of a dimension handle.
const RELATION_WORDS_END: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

fn relation_sketch_end(reader: &Reader<'_>) -> Option<usize> {
    if !reader
        .open
        .iter()
        .any(|(class, _)| &**class == "moRelDimension_c")
    {
        return None;
    }
    let reach = reader.p.checked_add(RELATION_WORDS_REACH)?;
    let run = reader.find(&M12345[..8], reader.p, reach)?;
    let len = run.checked_sub(reader.p)?;
    let words = reader.slice(reader.p, len);
    // The words can end with i32 `-1` and u32 `0`.
    let words = words.strip_suffix(&RELATION_WORDS_END).unwrap_or(words);
    let set = words.iter().filter(|&&byte| byte != 0).count();
    (set <= RELATION_WORD_BYTES
        && !words.windows(2).any(|pair| pair == [0xff, 0xff])
        && !(reader.p..run).any(|at| objat(reader, at)))
    .then_some(reader.p)
}

const POINT_STREAM_END_ZEROS: usize = 8;

pub(crate) fn sktail(reader: &mut Reader<'_>) -> Res<V> {
    if let Some(end) = relation_sketch_end(reader) {
        reader.p = end;
        return Ok(V::map([("plane", V::None)]));
    }
    let entries_end = tail_entries_end(reader);
    if let Some(end) = entries_end {
        reader.p = end;
    }
    let lead = SLOT_MAP_LEADS
        .into_iter()
        .find(|&lead| {
            let Some(at) = reader.p.checked_add(lead) else {
                return false;
            };
            reader.zeros(reader.p, lead)
                && off(at, 14).is_some_and(|end| end <= reader.len())
                && off(at, 4).is_some_and(|p| reader.pu32(p).is_ok_and(|cnt| cnt != 0))
                && off(at, 12).is_some_and(|p| objat(reader, p))
        })
        .or_else(|| slot_map_follows(reader).then_some(0))
        .unwrap_or(SLOT_MAP_LEADS[0]);
    let lead = if entries_end.is_some() { 0 } else { lead };
    let at = at_off(reader.p, lead, "sketch tail slot map lead")?;
    if reader.zeros(reader.p, lead) && off(at, 14).is_some_and(|end| end <= reader.len()) {
        let nxt = reader.pu32(at)?;
        let cnt = reader.pu32(at_off(at, 4, "sketch tail slot cnt")?)?;
        if 0 < cnt && cnt <= nxt && nxt < 4096 && off(at, 12).is_some_and(|p| objat(reader, p)) {
            reader.p = at_off(at, 8, "sketch tail slot map")?;
            for _ in 0..cnt {
                reader.u32()?;
                reader.ptr(Some(&["sgSlot_c"]))?;
            }
        } else if cnt == 0 && 0 < nxt && nxt < 4096 {
            reader.p = at_off(at, 8, "sketch tail empty slot map")?;
        }
    }
    let zeros_ = reader.zero_run(reader.p, 80);
    let mut blk = false;
    if let Some(base) = reader
        .p
        .checked_add(zeros_)
        .filter(|&base| off(base, 8).is_some_and(|end| end < reader.len()))
    {
        let a2 = reader.pu32(base)?;
        let n2 = reader.pu32(at_off(base, 4, "sketch tail n2")?)?;
        let after_8 = at_off(base, 8, "sketch tail after 8")?;
        if 0 < a2 && a2 < 64 && n2 > a2 && isclass(reader, after_8, &["sgBlock"])? {
            reader.skip(at_off(zeros_, 4, "sketch tail skip")?);
            let mut instances = 0_u32;
            while instances < a2 {
                reader.u32()?;
                let block = reader.ptr(Some(&["sgBlock"]))?;
                let held = block
                    .value()
                    .and_then(|value| value.get("instances").as_int())
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(1);
                instances = instances
                    .checked_add(held)
                    .ok_or_else(|| bad("sketch block instance count"))?;
            }
            blk = true;
        } else if a2 == 1
            && n2 == 0
            && reader.zeros(after_8, 4)
            && off(base, 12)
                .is_some_and(|p| reader.eq(p, &[3, 0, 0, 0]) || reader.eq(p, &[7, 0, 0, 0]))
        {
            reader.skip(at_off(zeros_, 8, "sketch tail skip")?);
        } else if 0 < n2 && n2 <= a2 && a2 < 4096 && objat(reader, after_8) {
            reader.skip(at_off(zeros_, 8, "sketch tail skip")?);
            for _ in 0..n2 {
                reader.ptr(None)?;
            }
        }
    }
    let p0 = reader.p;
    loop {
        let marker = reader.eq(reader.p, &[3, 0, 0, 0]) || reader.eq(reader.p, &[7, 0, 0, 0]);
        if marker && off(reader.p, 4).is_some_and(|p| reader.byte(p).is_ok_and(|b| b <= 1)) {
            break;
        }
        if reader.byte(reader.p)? != 0 {
            if !blk {
                return Err(bad(format!("sketch tail at +{}", reader.p)));
            }
            reader.p = p0;
            break;
        }
        reader.p = at_off(reader.p, 1, "sketch tail marker search")?;
    }
    let at_marker = (reader.eq(reader.p, &[3, 0, 0, 0]) || reader.eq(reader.p, &[7, 0, 0, 0]))
        && off(reader.p, 4).is_some_and(|p| reader.byte(p).is_ok_and(|b| b <= 1));
    if blk && !at_marker && objat(reader, reader.p) {
        return Ok(V::map([("plane", V::None)]));
    }
    if blk && !at_marker {
        tail_references(reader)?;
        reader.expect_zeros(4, "sketch tail u32 0 c")?;
    } else {
        let mk = reader.u32()?;
        if reader.byte(reader.p)? == 0 {
            let (stream, _) = located_blob(reader)?;
            reader.note_profile_body(stream);
        } else {
            reader.skip(1);
        }
        reader.expect_zeros(4, "sketch tail u32 0")?;
        let class = tail_references(reader)?;
        if mk == 3 || class == 0 {
            let marked = class != 0 && contour_group_at(reader, reader.p).is_some();
            if !marked {
                reader.expect_zeros(4, "sketch tail u32 0 b")?;
            }
        }
    }
    let Some(stated) = contour_group_at(reader, reader.p) else {
        return Err(bad("sketch tail 100000"));
    };
    reader.skip(4);
    if stated > 0 {
        let groups_ = reader.u16()?;
        let mut ids = Vec::new();
        if u32::from(groups_) != stated {
            return Err(bad("sketch tail group count"));
        }
        ids.extend(contour_groups(reader, groups_)?);
        ids.sort_unstable();
        let id_end = GROUP_ID_BASE
            .checked_add(u32::from(groups_))
            .ok_or_else(|| bad("sketch tail group id overflow"))?;
        if ids != (GROUP_ID_BASE..id_end).collect::<Vec<_>>() {
            return Err(bad(format!("sketch tail group ids {ids:?}")));
        }
        reader.ptr(None)?;
        return sketch_plane(reader);
    }
    reader.expect_bytes(&[0, 0], "sketch tail u16 0")?;
    reader.ptr(None)?;
    sketch_plane(reader)
}

/// The object pointer that ends an `sgSketch` tail and names the sketch's
/// plane (§2.3), recorded with the position it was read at.
fn sketch_plane(reader: &mut Reader<'_>) -> Res<V> {
    let site = reader.p;
    let plane = reader.ptr(None)?;
    reader.note_sketch_plane(site, &plane);
    Ok(V::map([("plane", V::from(plane))]))
}

pub(crate) fn extent(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    let reference = r.ptr(None)?;
    r.note_projection(at, &reference);
    Ok(V::from(reference))
}

/// The identifier (i32 `-2`) of an empty group's chain entry that names no
/// sketch chain.
const PLACEHOLDER_CHAIN_ID: u32 = 0xffff_fffe;
const EMPTY_GROUP_FLAG_HIGH: u32 = 16;
/// The bytes from an empty group's chain entry to its group size word: six
/// f64.
const EMPTY_CHAIN_VALUES: usize = 48;

/// Whether an empty group's chain entry at `at` (a u32 count, that many u32
/// and a u32) ends at a group size word followed by an object tag.
fn empty_chain_counted(r: &Reader<'_>, at: usize) -> Res<bool> {
    let c = usize::try_from(r.pu32(at)?).map_err(|_| bad("chain count exceeds address space"))?;
    if c > 4096 {
        return Ok(false);
    }
    for i in 0..c {
        let p = 4_usize
            .checked_mul(i)
            .and_then(|off| at.checked_add(4)?.checked_add(off))
            .ok_or_else(|| bad("empty chain entry"))?;
        if r.pu32(p)? > u32::from(u16::MAX) {
            return Ok(false);
        }
    }
    let size_at = 4_usize
        .checked_mul(c)
        .and_then(|off| {
            at.checked_add(8)?
                .checked_add(off)?
                .checked_add(EMPTY_CHAIN_VALUES)
        })
        .ok_or_else(|| bad("empty chain size"))?;
    Ok(chain_size_at(r, size_at))
}

/// Whether an empty group's chain entry at `at` is three u32 (a non-zero
/// identifier, a flag `0` or `1` and a small value) ending at a group size
/// word followed by an object tag. The value can be i32 `-2` when the size word follows.
fn empty_chain_uncounted(r: &Reader<'_>, at: usize) -> Res<bool> {
    let value = r.pu32(at_off(at, 8, "empty chain value")?)?;
    let size_at = at_off(at, 12 + EMPTY_CHAIN_VALUES, "empty chain size")?;
    let sized = chain_size_at(r, size_at);
    Ok(r.pu32(at)? != 0
        && r.pu32(at_off(at, 4, "empty chain flag")?)? <= 1
        && ((value < 256 && (sized || r.pu16(size_at)? <= 1))
            || (value == PLACEHOLDER_CHAIN_ID && sized)))
}

fn chain_size_at(r: &Reader<'_>, at: usize) -> bool {
    off(at, 4).is_some_and(|end| end <= r.len())
        && off(at, 2).is_some_and(|p| r.pu16(p).is_ok_and(tagword))
}

/// The bytes before an entity group's two u32: six zero bytes, i32 `-1` and 17 zero bytes.
const ENTITY_GROUP_LEAD: usize = 27;
const ENTITY_GROUP_CHAIN: u32 = 0xfffe;
const ENTITY_GROUP_IDS: u16 = 64;
const ENTITY_GROUP_TAIL: usize = 4;

fn entity_group_end(r: &Reader<'_>) -> Option<usize> {
    let lead = r.zeros(r.p, 6)
        && off(r.p, 6).is_some_and(|p| r.ffs(p, 4))
        && off(r.p, 10).is_some_and(|p| r.zeros(p, 17));
    let chain = r.p.checked_add(ENTITY_GROUP_LEAD + 10)?;
    if !lead
        || !sub(chain, 2).is_some_and(|p| r.zeros(p, 2))
        || r.pu32(chain).ok()? != ENTITY_GROUP_CHAIN
    {
        return None;
    }
    let n = r.pu16(chain.checked_add(4)?).ok()?;
    if !(1..=ENTITY_GROUP_IDS).contains(&n) {
        return None;
    }
    let id_bytes = 4_usize.checked_mul(usize::from(n))?;
    let tail = chain.checked_add(6)?.checked_add(id_bytes)?;
    r.zeros(tail, ENTITY_GROUP_TAIL)
        .then(|| tail.checked_add(ENTITY_GROUP_TAIL))
        .flatten()
}

fn ingroup(r: &mut Reader<'_>, k: u32) -> Res<u32> {
    if let Some(end) = (k == 0).then(|| entity_group_end(r)).flatten() {
        // Six zero bytes, i32 `-1`, 17 zero bytes, two u32 and u16 `0`, then one chain of entity
        // identifiers: u32 `0xfffe`, a u16 count, that many u32 and four zero bytes.
        r.p = end;
        return Ok(0);
    }
    if k == 0 {
        if r.zeros(r.p, 10) {
            r.skip(10);
            r.u32()?;
            r.expect_bytes(&[0, 0], "empty group u16 0")?;
            if r.u16()? > 1 {
                return Err(bad("empty group flag"));
            }
            r.expect_bytes(&[1, 0], "empty group u16 1")?;
        } else {
            // An offset tolerance and a u32 flag, the support type, and a
            // u16 flag and u16 `1` before the chains.
            let tolerance = r.f64()?;
            let flags = r.u32()?;
            if !tolerance.is_finite() || flags & 0xffff > 1 || flags >> 16 > EMPTY_GROUP_FLAG_HIGH {
                return Err(bad(format!("empty group tolerance at +{}", r.p)));
            }
            r.u32()?;
            if r.u16()? > 1 {
                return Err(bad("empty group flag"));
            }
            r.expect_bytes(&[1, 0], "empty group u16 1")?;
        }
        loop {
            let placeholder = r.pu32(r.p)? == PLACEHOLDER_CHAIN_ID
                && off(r.p, 4).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= 1))
                && off(r.p, 8).is_some_and(|p| r.pu32(p).is_ok_and(|w| w < 256));
            if placeholder || (!empty_chain_counted(r, r.p)? && empty_chain_uncounted(r, r.p)?) {
                r.skip(12);
            } else {
                let c = r.u32()?;
                if c > 4096 {
                    return Err(bad(format!("empty group chain count at +{}", r.p)));
                }
                for _ in 0..c {
                    r.u32()?;
                }
                // An optional u32 after the identifiers. Without it, the count after the six f64
                // is a small u16, not a class tag.
                let word_count =
                    |at: usize| off(at, 48).is_some_and(|p| r.pu16(p).is_ok_and(|v| !tagword(v)));
                if off(r.p, 4).is_some_and(word_count) || !word_count(r.p) {
                    r.u32()?;
                }
            }
            for _ in 0..6 {
                r.f64()?;
            }
            let v = r.u16()?;
            if v == 1 && !tagword(r.pu16(r.p)?) {
                continue;
            }
            return Ok(u32::from(v));
        }
    }
    for _ in 0..k {
        r.ptr(None)?;
    }
    for _ in 0..k {
        r.u32()?;
    }
    for _ in 0..k {
        let n = r.u16()?;
        for _ in 0..n {
            r.ptr(None)?;
        }
    }
    r.f64()?;
    r.u16()?;
    let st = r.u32()?;
    if (st == 0 || st == 4) && r.eq(r.p, &[0, 0]) {
        r.skip(2);
        return chains(r);
    }
    if st == 5 || st == CURVE_SUPPORT || st == face_support::FACE_SUPPORT {
        r.ptr(None)?;
        if st == face_support::FACE_SUPPORT && !objat(r, r.p) {
            super::contact::face_selection_tail(r)?;
            if let Some(v) = face_support::chain_and_body(r)? {
                return Ok(v);
            }
        }
        if r.eq(r.p, &SUPPORT_SEGMENT_HEAD) {
            // The handle's line segment: the three words and its two end
            // points.
            r.skip(SUPPORT_SEGMENT_HEAD.len());
            f64s(r, 6)?;
        }
        if r.zeros(r.p, 6) && off(r.p, 6).is_some_and(|p| r.eq(p, &GROUP_END_HEAD)) {
            // The group ends after its segment: u16 `0`, then the sketch's
            // settings.
            r.skip(2);
            return Ok(0);
        }
        return chains(r);
    }
    if st != 1 && st != 2 {
        return Err(bad(format!("group support type {st} at +{}", r.p)));
    }
    r.ptr(None)?;
    let bodies = support(r, i64::from(st))?;
    if st == 1 {
        if bodies.truthy() {
            r.expect_bytes(&[0, 0], "group u16 0")?;
        }
        r.u32()?;
        r.u32()?;
    }
    chains(r)
}

/// Zero bytes, i32 `-1` and zero bytes: the frame of a two-sentinel face-support block that is
/// not zero bytes alone.
const SUPPORT_MINUS_ONE_FRAME: [u8; 12] = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

/// Zero bytes before the four f64 of a face-support block: twelve, or eight in
/// some parts of `swVersion` 10000 (EV-55). The eight-byte form is taken when
/// the f64 that starts after eight bytes is a plain number and the f64 that
/// would start after twelve is not.
fn support_tail(r: &Reader<'_>, at: usize) -> Option<usize> {
    const SHORT: usize = 8;
    const LONG: usize = 12;
    let plain = |at: usize| {
        r.pf64(at)
            .is_ok_and(|v| v == 0.0 || (1e-30..=1e12).contains(&v.abs()))
    };
    let short_at = at.checked_add(SHORT)?;
    let long_at = at.checked_add(LONG)?;
    if r.zeros(at, SHORT) && plain(short_at) && (!r.zeros(at, LONG) || !plain(long_at)) {
        Some(SHORT)
    } else if r.zeros(at, LONG) {
        Some(LONG)
    } else {
        None
    }
}

/// The bytes up to the four f64, when the block at the read position has the two-sentinel face
/// form (EV-55), or its narrow form with a version number or a handle-block version when `narrow`.
fn two_sentinel_support_len(r: &Reader<'_>, narrow: bool) -> Option<usize> {
    let (word, frame, sentinel, reserved, version, end) = if narrow {
        (
            narrow_support::WORD,
            narrow_support::FRAME,
            narrow_support::FIRST_SENTINEL,
            narrow_support::RESERVED,
            narrow_support::VERSION,
            narrow_support::LEN,
        )
    } else {
        (
            wide_support::WORD,
            wide_support::FRAME,
            wide_support::FIRST_SENTINEL,
            wide_support::RESERVED,
            wide_support::VERSION,
            wide_support::LEN,
        )
    };
    let p = r.p;
    let frame_at = p.checked_add(frame)?;
    let frame_len = sentinel.checked_sub(frame)?;
    let framed = r.zeros(frame_at, frame_len) || r.eq(frame_at, &SUPPORT_MINUS_ONE_FRAME);
    let versioned = isver(r, p.checked_add(version)?);
    if r.zeros(p, word)
        && framed
        && r.eq(p.checked_add(sentinel)?, &M12345[..8])
        && r.zeros(p.checked_add(reserved)?, version.checked_sub(reserved)?)
        && versioned
    {
        support_tail(r, p.checked_add(end)?).and_then(|tail| end.checked_add(tail))
    } else {
        None
    }
}

const SUPPORT_WORDS_REACH: usize = 40;
const SUPPORT_WORD_MAX: u32 = 0xff;

/// The largest u32 a support block writes among its twelve zero bytes.
const SUPPORT_BLOCK_WORD_MAX: u32 = 2;

const SUPPORT_SELECTOR_IDS: usize = 64;

const SUPPORT_VERSION_LEAD: usize = 16;
const SUPPORT_VERSION_ZEROS: usize = 8;

pub(crate) fn support(r: &mut Reader<'_>, st: i64) -> Res<V> {
    if let Some(lead) = (0..=SUPPORT_VERSION_LEAD).find(|&k| {
        r.zeros(r.p, k)
            && off(r.p, k).is_some_and(|p| isver(r, p))
            && r.p
                .checked_add(k)
                .and_then(|p| p.checked_add(4))
                .is_some_and(|p| r.zeros(p, SUPPORT_VERSION_ZEROS))
            && r.p
                .checked_add(k)
                .and_then(|p| p.checked_add(4 + SUPPORT_VERSION_ZEROS))
                .is_some_and(|p| body_handle_block(r, p).is_some())
    }) {
        // Zero bytes and the version before a surface body's selector.
        r.skip(lead);
        r.u32()?;
        r.skip(SUPPORT_VERSION_ZEROS);
    }
    let selector = r
        .pu32(r.p)
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .is_some_and(|n| {
            (1..=SUPPORT_SELECTOR_IDS).contains(&n)
                && 4_usize
                    .checked_mul(n)
                    .and_then(|off| r.p.checked_add(4)?.checked_add(off))
                    .is_some_and(|p| r.ffs(p, 4))
                && 4_usize
                    .checked_mul(n)
                    .and_then(|off| r.p.checked_add(8)?.checked_add(off))
                    .is_some_and(|p| r.zeros(p, 8))
        });
    if st == 1 && selector {
        // A body selector in place of the u16 gap.
        super::feature::body_selector(r)?;
    } else if st == 1 {
        r.expect_bytes(&[0, 0], "support gap")?;
    } else if r.eq(r.p, &[1, 0, 0, 0, 0, 0, 0, 0]) {
        // u32 `1` in place of u32 `2`.
        r.skip(8);
    } else if r.zeros(r.p, 8) && off(r.p, 32).is_some_and(|p| r.eq(p, &M12345[..8])) {
        // u32 `0` in place of u32 `2` before a handle block with two i32 `-12345`.
        r.skip(8);
    } else {
        r.expect_bytes(&[2, 0, 0, 0, 0, 0, 0, 0], "support gap")?;
    }
    if r.eq(r.p, &[1, 0])
        && off(r.p, 2)
            .is_some_and(|p| isclass(r, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        r.skip(2);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        if r.zeros(r.p, 12) && off(r.p, 12).is_some_and(|p| !r.ffs(p, 4)) {
            r.skip(12);
        } else {
            r.expect_bytes(&zeros12_then(&[0xff; 4]), "support -1")?;
        }
    } else {
        let two_sentinel = two_sentinel_support_len(r, false).or_else(|| {
            if before_named_string(r) {
                two_sentinel_support_len(r, true)
            } else {
                None
            }
        });
        if let Some(len) = two_sentinel {
            r.p = at_off(r.p, len, "support sentinel len")?;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        if r.zeros(r.p, 8)
            && off(r.p, 12)
                .is_some_and(|p| r.eq(p, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]))
            && off(r.p, 24).is_some_and(|p| r.eq(p, &M12345[..8]))
            && off(r.p, 32).is_some_and(|p| r.zeros(p, 4))
            && off(r.p, 36).is_some_and(|p| handle_version(r, p))
        {
            r.skip(8);
            r.u32()?;
            r.skip(24);
            r.u32()?;
            r.expect_zeros(8, "support face 8 zero after the version")?;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        if r.zeros(r.p, 8)
            && off(r.p, 12)
                .is_some_and(|p| r.eq(p, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]))
            && off(r.p, 24).is_some_and(|p| r.eq(p, &M12345))
        {
            r.skip(8);
            r.u32()?;
            r.skip(12);
            handle_run(r)?;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        let q = r.p;
        let run = if ver_or(r, 99999) < SUPPORT_LONG_RUN_SINCE {
            SUPPORT_SHORT_RUN
        } else {
            SUPPORT_RUN
        };
        if r.zeros(q, 8)
            && off(q, 12).is_some_and(|p| r.zeros(p, 12))
            && off(q, 24).is_some_and(|p| r.eq(p, &M12345[..8]))
            && off(q, 32).is_some_and(|p| r.zeros(p, 4))
            && off(q, 36).is_some_and(|p| isver(r, p) || r.zeros(p, 4))
            && off(q, 40).is_some_and(|p| r.zeros(p, run))
        {
            r.p = q
                .checked_add(40)
                .and_then(|p| p.checked_add(run))
                .ok_or_else(|| bad("support run end"))?;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        let vals = |r: &Reader<'_>, q: usize| {
            off(q, 8).is_some_and(|p| r.zeros(p, 4))
                && (off(q, 28).is_some_and(|p| r.eq(p, &M12345))
                    || (off(q, 40).is_some_and(|p| r.zeros(p, 4))
                        && off(q, 44).is_some_and(|p| isver(r, p))))
        };
        if !vals(r, r.p) {
            if let Some(back) = r.p.checked_sub(4) {
                if r.zeros(back, 4) && vals(r, back) {
                    r.p = back;
                }
            }
        }
        r.expect_zeros(4, "support null form")?;
        if r.u32()? > 1 {
            return Err(bad("support null form u32"));
        }
        r.expect_zeros(4, "")?;
        r.u32()?;
        if r.zeros(r.p, 4)
            && off(r.p, 4).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= SUPPORT_BLOCK_WORD_MAX))
            && off(r.p, 8).is_some_and(|p| r.zeros(p, 4))
        {
            // A small u32 in the middle of the twelve zero bytes.
            r.skip(12);
        } else if let Some(run) = r.p.checked_add(12).and_then(|start| {
            let end = r.p.checked_add(SUPPORT_WORDS_REACH)?;
            (start..=end)
                .step_by(2)
                .find(|&q| r.eq(q, &M12345))
                .filter(|&run| {
                    (r.p..run).step_by(4).all(|q| {
                        r.pu32(q).is_ok_and(|w| {
                            w <= SUPPORT_WORD_MAX || q.checked_add(4).is_none_or(|n| n > run)
                        })
                    }) && !r.zeros(r.p, 12)
                })
        }) {
            // Zero bytes and small u32 words up to the -12345 run.
            r.p = run;
        } else {
            r.expect_zeros(12, "support zero bytes")?;
        }
        if !r.eq(r.p, &M12345)
            && (!off(r.p, 12).is_some_and(|p| r.zeros(p, 4))
                || !off(r.p, 16).is_some_and(|p| isver(r, p)))
        {
            return Err(bad("support -12345"));
        }
        r.skip(12);
        r.expect_zeros(4, "")?;
        if isver(r, r.p)
            || (!r.zeros(r.p, 4)
                && off(r.p, 4).is_some_and(|p| r.zeros(p, 12))
                && off(r.p, 16).is_some_and(|p| r.ffs(p, 4)))
        {
            // The version, or another word in its place.
            r.skip(4);
        }
        if (st == 1 || (st == 2 && r.zeros(r.p, 16)))
            && r.zeros(r.p, 12)
            && off(r.p, 12).is_some_and(|p| !r.ffs(p, 4))
        {
            // A face support's box, or a loop support's body count, follows
            // the twelve zero bytes at once.
            r.skip(12);
        } else {
            r.expect_bytes(&zeros12_then(&[0xff; 4]), "support block -1")?;
        }
    }
    if st == 1 {
        for _ in 0..4 {
            r.f64()?;
        }
    }
    blobs(r)
}

const FAV_SETTINGS_GROUPS: u16 = 256;
const GROUP_TOLERANCE_MAX: f64 = 1.0;

/// The u16 `2` and u16 `1` that open a sketch's settings words after a
/// support-type-5 group.
const GROUP_END_HEAD: [u8; 4] = [2, 0, 1, 0];

const CURVE_SUPPORT: u32 = 6;

/// The words before a face support's line segment: u32 `4`, u32 `1` and
/// u32 `0`.
const SUPPORT_SEGMENT_HEAD: [u8; 12] = [4, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

const SUPPORT_RUN: usize = 12;
/// The zero bytes after the version of a two-run support block before
/// `swVersion` 12000.
const SUPPORT_SHORT_RUN: usize = 8;
/// The first `swVersion` whose two-run support block writes twelve zero bytes
/// after its version.
const SUPPORT_LONG_RUN_SINCE: u32 = 12_000;

fn blobs(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    let mut out = Vec::new();
    for _ in 0..n {
        if r.eq(r.p, &SUPPORT_SEGMENT_HEAD) {
            // A line segment in place of a compressed body: its two end
            // points.
            r.skip(SUPPORT_SEGMENT_HEAD.len());
            out.push(f64s(r, 6)?);
            continue;
        }
        out.push(blob(r)?);
    }
    Ok(V::List(out))
}

const CHAIN_GROUP_END: usize = 78;

const HANDLE_CHAINS_MAX: u32 = 256;
const HANDLE_CHAIN_WORDS: usize = 3;
/// The zero bytes between a handle chain's last two u32 and its two f64 values.
const HANDLE_CHAIN_ZEROS: usize = 10;

fn handle_chain_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at)
        .is_ok_and(|n| (1..=HANDLE_CHAINS_MAX).contains(&n))
        && off(at, 4).is_some_and(|p| known_handle_at(r, p))
}

/// `n` handle chains: per chain a u32 count, that many handle objects, three u32, a u32 joint
/// count, that many u16, two u32, 10 zero bytes and two f64.
fn handle_chains(r: &mut Reader<'_>, n: u32) -> Res<()> {
    if n > HANDLE_CHAINS_MAX {
        return Err(bad(format!("handle chain list count at +{}", r.p)));
    }
    for _ in 0..n {
        let c = r.u32()?;
        if c > HANDLE_CHAINS_MAX {
            return Err(bad(format!("handle chain count at +{}", r.p)));
        }
        for _ in 0..c {
            r.ptr(None)?;
        }
        for _ in 0..HANDLE_CHAIN_WORDS {
            r.u32()?;
        }
        let joints = r.u32()?;
        if joints > c {
            return Err(bad(format!("handle chain joint count at +{}", r.p)));
        }
        for _ in 0..joints {
            r.u16()?;
        }
        r.u32()?;
        r.u32()?;
        r.expect_zeros(HANDLE_CHAIN_ZEROS, "handle chain zeros")?;
        r.f64()?;
        r.f64()?;
    }
    Ok(())
}

fn chains(r: &mut Reader<'_>) -> Res<u32> {
    loop {
        if let Some(gap) = empty_chain_entries(r) {
            r.skip(gap);
        }
        let c = if r.pu32(r.p)? != 0
            && off(r.p, 8).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= 1))
            && off(r.p, CHAIN_GROUP_END).is_some_and(|p| r.eq(p, &GROUP_END_HEAD))
        {
            // An identifier in place of the count of a chain without identifiers.
            r.skip(4);
            0
        } else {
            r.u32()?
        };
        for _ in 0..c {
            r.u32()?;
        }
        let a = r.u32()?;
        let mut fl = r.u32()?;
        if a <= 1 && fl > 255 {
            r.p = sub_at(r.p, 4, "chain rewind")?;
            fl = 0;
        }
        if fl == 0
            && off(r.p, 56).is_some_and(|p| r.eq(p, &[2, 0]))
            && off(r.p, 58).is_some_and(|p| isclass(r, p, &["sgPGMProfileData_c"]).unwrap_or(false))
        {
            r.f64()?;
            for _ in 0..6 {
                r.f64()?;
            }
            r.skip(2);
            r.ptr(Some(&["sgPGMProfileData_c"]))?;
            r.st.sk.set_pgmdone(true);
            return Ok(0);
        }
        if c == 0 && 0 < a && a < 4096 && fl <= 1 && r.pu32(r.p)? < 256 {
            r.u32()?;
        } else if (a > 1 && a != c) || fl > 255 {
            return Err(bad(format!("chain u32 0/1 at +{}", r.p)));
        }
        for _ in 0..6 {
            r.f64()?;
        }
        let v = r.u16()?;
        if v == 1 && !tagword(r.pu16(r.p)?) {
            continue;
        }
        if let Some(gap) = empty_chain_entries(r) {
            r.skip(gap);
            continue;
        }
        return Ok(u32::from(v));
    }
}

const EMPTY_CHAIN_ENTRY: usize = 14;
const EMPTY_CHAIN_ENTRIES_MAX: usize = 64;
fn empty_chain_entries(r: &Reader<'_>) -> Option<usize> {
    (1..=EMPTY_CHAIN_ENTRIES_MAX)
        .filter_map(|k| k.checked_mul(EMPTY_CHAIN_ENTRY))
        .find(|&z| {
            r.zeros(r.p, z) && off(r.p, z).is_some_and(|p| offset_chain_at(r, p).unwrap_or(false))
        })
}

const OFFSET_CHAIN_IDS: u32 = 64;

/// Whether a chain whose f64 values are followed by u16 `2` and an `sgPGMProfileData_c` starts at
/// `q`: a u32 count, that many identifiers, two u32 and seven f64.
fn offset_chain_at(r: &Reader<'_>, q: usize) -> Res<bool> {
    let c = r.pu32(q)?;
    if c == 0 || c > OFFSET_CHAIN_IDS {
        return Ok(false);
    }
    let id_bytes = 4_usize
        .checked_mul(usize::try_from(c).map_err(|_| bad("chain count"))?)
        .ok_or_else(|| bad("chain count bytes"))?;
    let values = q
        .checked_add(12)
        .and_then(|p| p.checked_add(id_bytes))
        .ok_or_else(|| bad("chain values offset"))?;
    Ok(off(values, 56).is_some_and(|p| r.eq(p, &[2, 0]))
        && off(values, 58).is_some_and(|p| isclass(r, p, &["sgPGMProfileData_c"]).unwrap_or(false)))
}

pub(crate) fn blob(r: &mut Reader<'_>) -> Res<V> {
    located_blob(r).map(|(_, data)| data)
}

fn located_blob(r: &mut Reader<'_>) -> Res<(usize, V)> {
    r.expect_bytes(&[0], "blob u8 0")?;
    let a = r.u32()?;
    r.expect_bytes(&[0], "blob u8 0 b")?;
    let stream = r.p;
    let b = r.u32()?;
    if a.checked_sub(5) != Some(b) {
        return Err(bad("blob lengths"));
    }
    let q = r.p;
    let ul = r.pu32(at_off(q, 16, "blob ul")?)?;
    let cl = r.pu32(at_off(q, 20, "blob cl")?)?;
    let compressed = r.slice(
        at_off(q, 24, "blob data")?,
        usize::try_from(cl).map_err(|_| bad("compressed length exceeds address space"))?,
    );
    let data = r.zlib_exact(compressed, ul)?;
    r.p = q
        .checked_add(usize::try_from(b).map_err(|_| bad("blob length exceeds address space"))?)
        .ok_or_else(|| bad("blob end"))?;
    Ok((stream, V::Bytes(data)))
}

fn iscomp(r: &Reader<'_>, q: usize) -> Res<bool> {
    isclass(r, q, &["moContextChainComponent_c", "moUnitComponent_c"])
}

/// Zero bytes after the version of a vertex projected into a sketch: 22, or 18
/// in a part of `swVersion` 10000 when the name follows (EV-50).
const VERTEX_BLOCK_TAIL: usize = 22;
const VERTEX_BLOCK_TAIL_SHORT: usize = 18;

pub(crate) fn vertex_block_tail(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if reader.zeros(at, VERTEX_BLOCK_TAIL) {
        Some(VERTEX_BLOCK_TAIL)
    } else if reader.zeros(at, VERTEX_BLOCK_TAIL_SHORT)
        && off(at, VERTEX_BLOCK_TAIL_SHORT).is_some_and(|p| reader.eq(p, &STRING_MARKER))
    {
        Some(VERTEX_BLOCK_TAIL_SHORT)
    } else {
        None
    }
}

/// Where a mate selection's trailer starts after its entry ends at `at`:
/// past zero bytes and at most one version number, within
/// [`MATE_SELECTION_GAP`] bytes.
pub(crate) fn mate_selection_start(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let mut q = at;
    let mut version = false;
    let start_at = |q: usize| {
        let kind = off(q, 6).is_some_and(|p| {
            reader
                .pu32(p)
                .is_ok_and(|kind| kind <= super::ctx::MATE_SELECTION_KIND_MAX)
        });
        (reader.eq(q, &[0, 0, 1, 0, 0, 0])
            && kind
            && off(q, 14).is_some_and(|p| reader.eq(p, &[1, 0]) || reader.zeros(p, 8)))
            // u32 `3`, the kind, a u32, the identifier and a transform.
            || (reader.eq(q, &[0, 0, 3, 0, 0, 0])
                && kind
                && off(q, 18).is_some_and(|p| reader.eq(p, &[1, 0]) || reader.zeros(p, 8)))
            // u32 `0` in place of u32 `1`, a non-zero identifier and a transform.
            || (reader.zeros(q, 6)
                && kind
                && off(q, 10).is_some_and(|p| reader.pu32(p).is_ok_and(|id| id != 0))
                && off(q, 14).is_some_and(|p| reader.eq(p, &[1, 0])))
    };
    let limit = at.checked_add(MATE_SELECTION_GAP)?;
    while q <= limit {
        if start_at(q) {
            return Some(q);
        }
        if !version && isver(reader, q) {
            version = true;
            q = q.checked_add(4)?;
        } else if reader.byte(q).ok()? == 0 {
            q = q.checked_add(1)?;
        } else {
            return None;
        }
    }
    None
}

const PLANE_LINE_REACH: usize = 160;
/// The bytes of that handle block: three i32 `-12345`, u32 `0`, the version, twelve zero bytes
/// and i32 `-1`.
const PLANE_LINE_HANDLE: usize = 36;
const LINE_FRAME_VALUES: usize = 10;
const LINE_FRAME_TAIL: usize = 32;
const LINE_DIRECTION_FLAGGED_VALUES: usize = 6;

/// A line's direction block: a zero byte before the next object, or 21 bytes (the second a
/// flag byte), u16 `1`, six zero bytes, three f64 and, with the flag set, six more f64.
fn line_direction(r: &mut Reader<'_>) -> Res<V> {
    if r.zeros(r.p, 1) && off(r.p, 1).is_some_and(|p| objat(r, p)) {
        r.skip(1);
        return Ok(V::None);
    }
    let frame = 8 * LINE_FRAME_VALUES;
    if r.zeros(r.p, frame) && off(r.p, frame).is_some_and(|p| super::frame::transform_pair_at(r, p))
    {
        // A box and a point and normal, two transforms (u16 `0`, three f64 and a scale f64 `1`),
        // an f64 and zero bytes before the next object.
        let mut values = super::feature::f64s(r, LINE_FRAME_VALUES)?;
        for transform in super::frame::read_transform_pair(r, true)? {
            values.extend(transform);
        }
        values.push(V::from(r.f64()?));
        let Some(next) = object_after_zeros(r, r.p, LINE_FRAME_TAIL) else {
            return Err(bad(format!("line frame tail at +{}", r.p)));
        };
        r.p = next;
        return Ok(V::List(values));
    }
    let flagged = off(r.p, 1).is_some_and(|p| r.eq(p, &[1]));
    if !r.zeros(r.p, 1) || !off(r.p, 2).is_some_and(|p| r.zeros(p, 19)) {
        return Err(bad(format!("line direction at +{}", r.p)));
    }
    r.skip(21);
    r.expect_bytes(&[1, 0], "line direction u16 1")?;
    r.expect_zeros(6, "line direction zero bytes")?;
    let count = if flagged {
        3 + LINE_DIRECTION_FLAGGED_VALUES
    } else {
        3
    };
    let values = (0..count)
        .map(|_| r.f64().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    Ok(V::List(values))
}

const LINE_NAME_LEAD: usize = 8;
const EXTENT_FACE_REACH: usize = 160;
/// The offset of that box from a run of two i32 `-12345`.
const EXTENT_FACE_VALUES_AT: usize = 24;

/// The bytes from that version to a mate's selected slot's two points: twelve zero bytes, i32
/// `-1`, eight f64 and a zero byte.
const CSEH_SLOT_POINTS: usize = 16 + 64 + 1;
/// The most bytes after a component sketch handle's transform tail version before the next object.
const CSEH_TRANSFORM_TAIL: usize = 32;

/// A component sketch entity handle's component transforms in place of its handle block, then a
/// zero byte, four u32, the version and bytes up to the next object, and the entity's backed-up
/// geometry and name when they follow.
fn cseh_transforms(r: &mut Reader<'_>) -> Res<V> {
    let mut n = super::feature::component_transform::component_transform_pair(r)?;
    r.expect_zeros(1, "cseh transform tail zero byte")?;
    let words = (0..4)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    if !isver(r, r.p) {
        return Err(bad(format!("cseh transform tail version at +{}", r.p)));
    }
    r.skip(4);
    if r.p.checked_add(CSEH_SLOT_POINTS).is_some_and(|points| {
        r.st.mate
            && r.zeros(r.p, 12)
            && off(r.p, 12).is_some_and(|p| r.ffs(p, 4))
            && sub(points, 1).is_some_and(|p| r.zeros(p, 1))
            && off(points, 48).is_some_and(|p| r.zeros(p, 4))
            && off(points, 52).is_some_and(|p| objat(r, p))
    }) {
        // In a mate, a selected slot: twelve zero bytes, i32 `-1`, its line (a range of two f64,
        // a point and a direction), a zero byte, two points, u32 `0` and the slot's axis.
        r.skip(16);
        n.set("line", f64s(r, 8)?);
        r.skip(1);
        n.set("points", f64s(r, 6)?);
        r.skip(4);
        if r.tagged_class_at(r.p)
            .is_some_and(|class| &**class == "moTempAxisRef_w")
        {
            n.set("axis", V::from(r.ptr(None)?));
        }
        n.set("words", V::List(words));
        return Ok(n);
    }
    let reach = at_off(r.p, CSEH_TRANSFORM_TAIL, "cseh transform tail reach")?;
    let Some(next) = (r.p..reach).find(|&q| objat(r, q)) else {
        return Err(bad(format!("cseh transform tail at +{}", r.p)));
    };
    n.set("words", V::List(words));
    let tail_len = sub_at(next, r.p, "cseh transform tail len")?;
    n.set("tail", V::Bytes(r.slice(r.p, tail_len).to_vec()));
    r.jump(next)?;
    cseh_backed(r, &mut n)?;
    Ok(n)
}

fn backed_geometry_at(r: &Reader<'_>, at: usize) -> bool {
    class_ends_with(r, at, &["BackedUpData_c"])
}

fn cseh_backed(r: &mut Reader<'_>, n: &mut V) -> Res<()> {
    if backed_geometry_at(r, r.p) {
        // The entity's backed-up geometry, zero bytes and its name.
        n.set("geometry", V::from(r.ptr(None)?));
        if let Some(name) = r.string_after_zeros(r.p, CSEH_TRANSFORM_TAIL) {
            r.p = name;
            n.set("name", V::Str(r.cstring()?));
        }
    }
    Ok(())
}

const EXT_TRANSFORMS_LEAD: usize = 128;

/// Whether a component sketch handle's transform tail stands at `at`: a zero byte, four u32, the
/// version and an object within [`CSEH_TRANSFORM_TAIL`] bytes.
fn handle_tail_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(start) = at.checked_add(21) else {
        return false;
    };
    let Some(end) = start.checked_add(CSEH_TRANSFORM_TAIL) else {
        return false;
    };
    r.zeros(at, 1) && off(at, 17).is_some_and(|p| isver(r, p)) && (start..end).any(|q| objat(r, q))
}

/// Where a component sketch handle's transforms and their tail stand behind a zero run at `at`.
fn handle_transforms_after_zeros(r: &Reader<'_>, at: usize) -> Option<usize> {
    use super::feature::component_transform::{
        component_transform_pair_end, component_transforms_at,
    };
    let start = at.checked_add(r.zero_run(at, EXT_TRANSFORMS_LEAD))?;
    (component_transforms_at(r, start)
        && component_transform_pair_end(r, start).is_some_and(|end| handle_tail_at(r, end)))
    .then_some(start)
}

/// The bytes before an edge circle's values: eight `ff` bytes and six zero bytes.
const EDGE_CIRCLE_MARK: [u8; 14] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0,
];
const EDGE_CIRCLE_VALUES: usize = 7;
const EDGE_CIRCLE_HANDLE_REACH: usize = 128;

/// The position of the eight `ff` bytes and six zero bytes that open an edge circle after its
/// handle block at `from`, when seven f64, a u32 flag `0` or `1` and u32 `0` follow and no object
/// stands before them.
pub(crate) fn edge_circle_mark(r: &Reader<'_>, from: usize) -> Option<usize> {
    let reach = from.checked_add(EDGE_CIRCLE_HANDLE_REACH)?;
    let mark = r.find(&EDGE_CIRCLE_MARK, from, reach)?;
    let flag_at = mark.checked_add(const { EDGE_CIRCLE_MARK.len() + 8 * EDGE_CIRCLE_VALUES })?;
    ((from..mark).all(|q| !objat(r, q))
        && r.pu32(flag_at).is_ok_and(|flag| flag <= 1)
        && off(flag_at, 4).is_some_and(|p| r.zeros(p, 4)))
    .then_some(mark)
}

const SYNCH_EDGE_REACH: usize = 256;
const SYNCH_EDGE_POINT_AT: usize = 24;
const SYNCH_EDGE_VALUES_AT: usize = 92;
const SYNCH_EDGE_VALUES: usize = 10;
const SYNCH_EDGE_HANDLE: usize = SYNCH_EDGE_VALUES_AT + 8 * SYNCH_EDGE_VALUES + 4;

/// Whether a loft synchronization reference's edge handle block stands at `at` before the next
/// object: two i32 `-12345`, u32 `0`, the version, eight zero bytes, a point, an f64, u32 `1`,
/// twelve zero bytes, f64 `1`, u16 `0`, u32 `1`, i32 `-1`, u16 `0`, ten f64 and u32 `0`.
fn synch_edge_handle_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &M12345[..8])
        && off(at, 8).is_some_and(|p| r.zeros(p, 4))
        && off(at, 12).is_some_and(|p| isver(r, p))
        && off(at, 16).is_some_and(|p| r.zeros(p, 8))
        && (0..4).all(|i| {
            at.checked_add(SYNCH_EDGE_POINT_AT)
                .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && off(at, 56).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
        && off(at, 60).is_some_and(|p| r.zeros(p, 12))
        && off(at, 72).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
        && off(at, 80).is_some_and(|p| r.eq(p, &[0, 0, 1, 0, 0, 0]))
        && off(at, 86).is_some_and(|p| r.ffs(p, 4))
        && off(at, 90).is_some_and(|p| r.zeros(p, 2))
        && (0..SYNCH_EDGE_VALUES).all(|i| {
            at.checked_add(SYNCH_EDGE_VALUES_AT)
                .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && off(at, SYNCH_EDGE_HANDLE - 4).is_some_and(|p| r.zeros(p, 4))
        && off(at, SYNCH_EDGE_HANDLE).is_some_and(|p| objat(r, p))
}

const SYNCH_GROUP_REACH: usize = 1024;
/// The offset of the four f64 (a point and a value, in either order) in a loft synchronization
/// group's handle block.
const SYNCH_GROUP_VALUES_AT: usize = 36;
const SYNCH_GROUP_VALUES: usize = 4;
const SYNCH_GROUP_HANDLE: usize = 92;

const SYNCH_BOX_VALUES_LEAD: usize = 128;
const SYNCH_BOX_VALUES: usize = 16;

/// Where a loft synchronization group's box-form handle block at `at` ends: three i32 `-12345`,
/// u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes, f64 `1`, a flag byte,
/// eight `ff` bytes, six zero bytes, u32 `0` or `1`, i32 `-1`, u16 `0`, a box of four f64, zero
/// bytes and non-zero f64 values.
fn synch_group_box_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let head = at.checked_add(44)?;
    let box_at = head.checked_add(9 + 8 + 6 + 10)?;
    if !(three_sentinel_head_at(r, at)
        && off(at, 32).is_some_and(|p| r.ffs(p, 4))
        && off(at, 36).is_some_and(|p| r.zeros(p, 8))
        && r.pf64(head).is_ok_and(|v| v == 1.0)
        && off(head, 8).is_some_and(|p| r.byte(p).is_ok_and(|flag| flag <= 1))
        && off(head, 9).is_some_and(|p| r.ffs(p, 8))
        && off(head, 17).is_some_and(|p| r.zeros(p, 6))
        && off(head, 23).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= 1))
        && off(head, 27).is_some_and(|p| r.ffs(p, 4))
        && off(head, 31).is_some_and(|p| r.zeros(p, 2))
        && (0..4).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| box_at.checked_add(d))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        }))
    {
        return None;
    }
    let after = box_at.checked_add(32)?;
    let values_end = |values: usize| {
        let n = (0..SYNCH_BOX_VALUES)
            .take_while(|&i| {
                8_usize
                    .checked_mul(i)
                    .and_then(|d| values.checked_add(d))
                    .is_some_and(|p| {
                        r.pf64(p).is_ok_and(|v| {
                            v.is_finite() && v != 0.0 && v.abs() < 1e6 && v.abs() > 1e-30
                        })
                    })
            })
            .count();
        (n > 0)
            .then(|| 8_usize.checked_mul(n).and_then(|d| values.checked_add(d)))
            .flatten()
    };
    // The low bytes of the first value can be zero, so that the values start inside the run.
    let run = r.zero_run(after, SYNCH_BOX_VALUES_LEAD);
    (0..=run)
        .rev()
        .take(1 + F64_LOW_BYTES)
        .filter_map(|z| after.checked_add(z).and_then(values_end))
        .find(|&end| objat(r, end))
        .or_else(|| after.checked_add(run).and_then(values_end))
}

/// The most low bytes that are zero in an f64 that is not zero.
const F64_LOW_BYTES: usize = 7;

/// Whether a loft synchronization reference's entity group handle block stands at `at` before
/// the next object: three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, four
/// f64 (a point and a value), u32 `1`, an identifier, eight zero bytes and f64 `1`.
fn synch_group_handle_at(r: &Reader<'_>, at: usize) -> bool {
    three_sentinel_head_at(r, at)
        && off(at, 32).is_some_and(|p| r.ffs(p, 4))
        && (0..SYNCH_GROUP_VALUES).all(|i| {
            at.checked_add(SYNCH_GROUP_VALUES_AT)
                .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && off(at, 68).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
        && off(at, 76).is_some_and(|p| r.zeros(p, 8))
        && off(at, 84).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
        && off(at, SYNCH_GROUP_HANDLE).is_some_and(|p| objat(r, p))
}

/// Whether a sketch arc's circle stands at `at` after its parameter range: byte `0`, eight `ff`
/// bytes, six zero bytes, the circle's seven f64, a u32 flag `0` or `1` and u16 `0`.
fn arc_circle_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(flag_at) =
        at.checked_add(const { 1 + EDGE_CIRCLE_MARK.len() + 8 * EDGE_CIRCLE_VALUES })
    else {
        return false;
    };
    r.zeros(at, 1)
        && off(at, 1).is_some_and(|p| r.eq(p, &EDGE_CIRCLE_MARK))
        && r.pu32(flag_at).is_ok_and(|flag| flag <= 1)
        && off(flag_at, 4).is_some_and(|p| r.zeros(p, 2))
}

fn arc_range_before_circle_at(r: &Reader<'_>, at: usize) -> bool {
    (0..2).all(|i| {
        8_usize
            .checked_mul(i)
            .and_then(|d| at.checked_add(d))
            .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
    }) && off(at, 16).is_some_and(|p| arc_circle_at(r, p))
}

const FRAMED_POINT_VALUES_REACH: usize = 1024;

fn framed_values_after_point(r: &Reader<'_>, at: usize) -> bool {
    r.st.core.framed
        && (0..3).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && at
            .checked_add(POINT_BYTES)
            .and_then(|p| {
                super::feature::next_object_within(r, p, FRAMED_POINT_VALUES_REACH)
                    .ok()
                    .flatten()
            })
            .is_some()
}

/// The circle of an edge: eight `ff` bytes, six zero bytes, seven f64 and a u32 flag `0` or `1`.
fn edge_circle(r: &mut Reader<'_>) -> Res<(V, u32)> {
    r.expect_bytes(&EDGE_CIRCLE_MARK, "edge circle mark")?;
    let circle = f64s(r, EDGE_CIRCLE_VALUES)?;
    let flag = r.u32()?;
    if flag > 1 {
        return Err(bad(format!(
            "edge circle flag at +{}",
            r.p.checked_sub(4).unwrap_or(r.p)
        )));
    }
    Ok((circle, flag))
}

fn arc_circle(r: &mut Reader<'_>) -> Res<(V, u32)> {
    r.skip(1);
    let circle = edge_circle(r)?;
    r.skip(2);
    Ok(circle)
}

/// The bytes from a vertex entry's end at `at` to its name: six zero bytes,
/// then a block whose offsets are: two i32 `-12345` at +20, u32 `0` at +28,
/// the version at +32 and zero bytes. A named block writes eighteen zero
/// bytes and the name at +54, and its version can be zero; an unnamed one
/// writes 22 zero bytes.
pub(crate) fn vertex_handle_len(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let blk = at.checked_add(6)?;
    let head = reader.zeros(at, 6)
        && off(blk, 20).is_some_and(|p| reader.eq(p, &M12345[..8]))
        && off(blk, 28).is_some_and(|p| reader.zeros(p, 4));
    let tail = vertex_block_tail(reader, blk.checked_add(36)?)?;
    let ver_at = blk.checked_add(32)?;
    let version =
        isver(reader, ver_at) || (tail == VERTEX_BLOCK_TAIL_SHORT && reader.zeros(ver_at, 4));
    (head && version)
        .then(|| 42_usize.checked_add(tail))
        .flatten()
}

const EDGE_CIRCLE_GAP: usize = 512;

/// Whether a mate selection's head (u32 `1`, a small u32, an identifier and a
/// frame slot) starts at `at`.
fn selection_head(reader: &Reader<'_>, at: usize) -> bool {
    reader.eq(at, &[1, 0, 0, 0])
        && off(at, 4).is_some_and(|p| {
            reader
                .pu32(p)
                .is_ok_and(|kind| kind <= super::ctx::MATE_SELECTION_KIND_MAX)
        })
        && off(at, 12).is_some_and(|p| reader.eq(p, &[1, 0]) || reader.zeros(p, 8))
}

const MATE_SELECTION_GAP: usize = 96;

const FACE_HANDLE_REACH: usize = 96;
/// The bytes from that run to the face's box: the run, u32 `0`, the version
/// and twelve zero bytes.
const FACE_BOX_LEAD: usize = 32;
const FACE_BARE_TAIL_ZEROS: usize = 16;
/// The offset of an edge curve reference's f64 `1` from its handle block's -12345 run.
const CURVE_EDGE_SCALE_AT: usize = 32;
/// The offset of the version in an edge curve's handle block with three i32 -12345.
const CURVE_EDGE_LONG_VERSION_AT: usize = 16;
/// The offset of that block's f64 `1`.
const CURVE_EDGE_LONG_SCALE_AT: usize = 40;
/// The most zero bytes before a curve reference's handle block with its compressed body.
const CURVE_BODY_LEAD: usize = 128;
const CURVE_BODY_ID_AT: usize = 8;
/// The offset of that block's three i32 -12345.
const CURVE_BODY_RUN_AT: usize = 24;
const CURVE_BODY_VERSION_AT: usize = 40;
/// The offset of that block's f64 `1`.
const CURVE_BODY_SCALE_AT: usize = 64;
const CURVE_BODY_FLAG_AT: usize = 72;
const CURVE_BODY_AT: usize = 73;

/// Where a curve reference's handle block with its compressed body starts after zero bytes at
/// `at`: u32 `1`, u32 `0`, an identifier, 12 zero bytes, three i32 -12345, u32 `0`, the version,
/// 20 zero bytes, f64 `1`, a byte `1` and the body.
fn curve_body_block_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    let block = at.checked_add(r.zero_run(at, CURVE_BODY_LEAD))?;
    let ok = r.eq(block, &[1, 0, 0, 0])
        && off(block, 4).is_some_and(|p| r.zeros(p, 4))
        && off(block, CURVE_BODY_ID_AT + 4).is_some_and(|p| r.zeros(p, 12))
        && off(block, CURVE_BODY_RUN_AT).is_some_and(|p| three_sentinel_head_at(r, p))
        && off(block, CURVE_BODY_SCALE_AT - 8).is_some_and(|p| r.zeros(p, 8))
        && off(block, CURVE_BODY_SCALE_AT).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
        && off(block, CURVE_BODY_FLAG_AT).is_some_and(|p| r.byte(p).is_ok_and(|b| b == 1))
        && off(block, CURVE_BODY_AT).is_some_and(|p| super::feature::isblob(r, p).unwrap_or(false));
    ok.then_some(block)
}
/// The zero bytes after that reference's two i32 `-1`.
const CURVE_EDGE_TAIL_ZEROS: usize = 6;
/// The zero bytes after the version of a face handle block with two i32 -12345.
const FACE_TWO_RUN_ZEROS: usize = 8;
const FACE_TWO_RUN_BOX_LEAD: usize = 24;
/// The bytes from the box to the next object: four f64, u32 `0`, two u32 and
/// u16 `0`.
const FACE_BOX_TAIL: usize = 46;

/// The bytes between a sketch entity's face reference and its backed-up
/// geometry when no context chain stands there; the last six are i32 `-1`
/// and u16 `0`.
const FACE_ENTITY_BLOCK: usize = 64;

const BODY_HANDLE_IDS: u32 = 64;
/// The zero bytes after the i32 `-1` that ends those identifiers.
const BODY_HANDLE_ZEROS: usize = 16;
/// The longer zero run after the version before a surface body reference's handle block.
const BODY_BLOCK_VERSION_ZEROS: usize = 12;
/// The bytes from the second identifier to the -12345 run: the identifier, u32 `0`, i32 `-1` and
/// u32 `0`.
const BODY_HANDLE_RUN_LEAD: usize = 16;
/// The bytes from the -12345 run to the u32 after the version: the run, u32 `0`, the version and
/// twelve zero bytes.
const BODY_HANDLE_WORD_LEAD: usize = 32;
const BODY_HANDLE_SHORT_TAIL_ZEROS: usize = 4;
/// The zero bytes after that u32 before the next object.
const BODY_HANDLE_TAIL_ZEROS: usize = 6;

/// The offset of the second identifier in a surface body reference's handle block at `at`: a u32
/// count, that many identifiers, i32 `-1` and sixteen zero bytes; then the second identifier, u32
/// `0`, i32 `-1`, u32 `0`, the -12345 run, u32 `0`, the version, twelve zero bytes and a u32.
fn body_handle_block(r: &Reader<'_>, at: usize) -> Option<usize> {
    let n = r
        .pu32(at)
        .ok()
        .filter(|n| (1..=BODY_HANDLE_IDS).contains(n))?;
    let id_bytes = 4_usize.checked_mul(usize::try_from(n).ok()?)?;
    let ids_end = at.checked_add(4)?.checked_add(id_bytes)?;
    let second = ids_end.checked_add(4 + BODY_HANDLE_ZEROS)?;
    let run = second.checked_add(BODY_HANDLE_RUN_LEAD)?;
    let word = run.checked_add(BODY_HANDLE_WORD_LEAD)?;
    (r.ffs(ids_end, 4)
        && off(ids_end, 4).is_some_and(|p| r.zeros(p, BODY_HANDLE_ZEROS))
        && off(second, 4).is_some_and(|p| r.zeros(p, 4))
        && off(second, 8).is_some_and(|p| r.ffs(p, 4))
        && sub(run, 4).is_some_and(|p| r.zeros(p, 4))
        && three_sentinel_head_at(r, run)
        && off(word, 4).is_some_and(|p| r.zeros(p, 4)))
    .then_some(second)
}

/// The offset of the -12345 run in an end point reference's handle block, from its u32 `1`.
const END_POINT_RUN_AT: usize = 24;

const EXTENT_FACE_TAIL_BACK: usize = 2;
const EXTENT_FACE_TAIL_ZEROS: usize = 12;
/// The offset of the tail's three i32 `-12345` from its start.
const EXTENT_FACE_TAIL_RUN: usize = 28;

/// Whether the handle tail of a converted face starts [`EXTENT_FACE_TAIL_BACK`] bytes before
/// `at`: zero bytes, then the three i32 `-12345` at their offset.
fn extent_face_tail_at(reader: &Reader<'_>, at: usize) -> bool {
    sub(at, EXTENT_FACE_TAIL_BACK).is_some_and(|start| {
        reader.zeros(start, EXTENT_FACE_TAIL_ZEROS)
            && off(start, EXTENT_FACE_TAIL_RUN).is_some_and(|p| reader.eq(p, &M12345))
    })
}

/// Whether a handle block's three i32 `-12345`, u32 `0`, version and twelve zero bytes stand at
/// `at`.
pub(crate) fn three_sentinel_head_at(r: &Reader<'_>, at: usize) -> bool {
    off(at, sentinel_box::VERSION).is_some_and(|p| isver(r, p)) && handle_run_end(r, at).is_some()
}

/// Where the parameter box of a sketch extent's face starts and ends, within
/// [`EXTENT_FACE_REACH`] bytes of `at`: a handle block of two i32 `-12345`, u32 `0`, the version
/// and eight zero bytes, or of three i32 `-12345`, u32 `0`, the version and twelve zero bytes,
/// stands before its four f64.
fn extent_face_box(r: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    let reach = at.checked_add(EXTENT_FACE_REACH)?;
    (at..reach).find_map(|q| {
        if three_sentinel_head_at(r, q) {
            return Some((
                q.checked_add(sentinel_box::BOX)?,
                q.checked_add(sentinel_box::LEN)?,
            ));
        }
        let version = q.checked_add(12)?;
        let values = q.checked_add(EXTENT_FACE_VALUES_AT)?;
        let third = sub(q, 4).is_some_and(|at| r.eq(at, &M12345[..4]));
        (r.eq(q, &M12345[..8])
            && !third
            && off(q, 8).is_some_and(|p| r.zeros(p, 4))
            && isver(r, version)
            && off(version, 4).is_some_and(|p| r.zeros(p, EXTENT_FACE_VALUES_AT - 16)))
        .then(|| values.checked_add(32).map(|end| (values, end)))
        .flatten()
    })
}

/// `moSketchExtRef_w`, `moSingleFaceRef_w`, ... (`sketchextref`).
pub(crate) fn sketchextref(reader: &mut Reader<'_>) -> Res<V> {
    let me = reader
        .last_class()
        .map_or_else(String::new, |c| c.to_string());
    let in_extent = reader
        .trace
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|frame| &*frame.class == "sgExtEnt_c");
    let entry = reader.ptr(None)?;
    let at = reader.p;
    if at == reader.len() {
        return Ok(V::from(entry));
    }
    if reader.st.reference.mate_reference {
        return mate_reference_tail(reader, entry);
    }
    if in_extent
        && me == "moSketchExtRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && extent_face_tail_at(reader, at)
    {
        // The handle tail of a converted face starts in the last two zero bytes of the face.
        reader.p = sub_at(at, EXTENT_FACE_TAIL_BACK, "extent face tail back")?;
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if !reader.st.mate
        && me == "moCylinderRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && context_component_at(reader, at, false)
    {
        // The in-context form of a cylinder: u16 `0`, u16 `1`, a context component, twelve zero
        // bytes, i32 `-1`, the box and the cylinder (eleven f64), seven zero bytes and u16 `3`.
        let snapshot = reader.snapshot();
        reader.skip(4);
        let context = reader.ptr(None)?;
        if let Some((values_at, end)) = in_context_cylinder_at(reader, reader.p) {
            reader.p = values_at;
            let values = f64s(reader, IN_CONTEXT_CYLINDER_VALUES)?;
            reader.p = end;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("context", V::from(context)),
                ("values", values),
            ]));
        }
        reader.restore(snapshot);
    }
    if !reader.st.mate
        && me == "moSingleFaceRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && context_component_at(reader, at, false)
    {
        // The in-context form: u16 `0`, u16 `1` and a context component (with the component
        // transforms and the face's handle block).
        let snapshot = reader.snapshot();
        reader.skip(4);
        let context = reader.ptr(None)?;
        let box_at = if reader.zeros(reader.p, 12)
            && off(reader.p, 12).is_some_and(|p| in_context_face_body_at(reader, p, 1))
        {
            reader.p.checked_add(12)
        } else {
            // Values and a version block between the context component and the box.
            reader
                .p
                .checked_add(IN_CONTEXT_FACE_VALUES_REACH)
                .and_then(|reach| {
                    (reader.p..reach).find(|&q| {
                        sub(q, 4).is_some_and(|p| reader.ffs(p, 4))
                            && in_context_face_body_at(reader, q, 4)
                    })
                })
        };
        if let Some(box_at) = box_at {
            // Twelve zero bytes (or values up to i32 `-1`) and the face's box, then u32 `1`, a
            // compressed body of the face's feature and u16 `0`, two u32 and an optional solid
            // body after u16 `0`.
            let lead_len = sub_at(box_at, reader.p, "in-context face lead len")?;
            let lead = V::Bytes(reader.slice(reader.p, lead_len).to_vec());
            reader.p = box_at;
            let frame = f64s(reader, 4)?;
            reader.skip(4);
            let body = blob(reader)?;
            reader.expect_zeros(2, "in-context face u16 0 after the body")?;
            let words = V::List(vec![V::from(reader.u32()?), V::from(reader.u32()?)]);
            let solid = if reader.zeros(reader.p, 2)
                && off(reader.p, 2)
                    .is_some_and(|p| isclass(reader, p, &["moSolidRef_w"]).unwrap_or(false))
            {
                // u16 `0`, then the solid body with its body selector and handle block.
                reader.skip(2);
                let solid = reader.ptr(None)?;
                super::feature::body_selector(reader)?;
                super::endspec::up_to_body_handle(reader)?;
                let context_lead = if context_component_at(reader, reader.p, false) {
                    Some(4)
                } else {
                    // The handle block can end with the form's u16 `0`.
                    (sub(reader.p, 2).is_some_and(|p| context_component_at(reader, p, false)))
                        .then_some(2)
                };
                if let Some(lead) = context_lead {
                    // The body's own in-context form: its context component, zero bytes, u32 `1`
                    // and a compressed body, then words up to the next object.
                    reader.skip(lead);
                    reader.ptr(None)?;
                    if let Some(z) = (0..=IN_CONTEXT_BODY_LEAD).find(|&z| {
                        (reader.zeros(reader.p, z) || in_context_body_ffs_lead(reader, z))
                            && off(reader.p, z).is_some_and(|p| reader.eq(p, &[1, 0, 0, 0]))
                            && reader
                                .p
                                .checked_add(z)
                                .and_then(|p| p.checked_add(4))
                                .is_some_and(|p| super::feature::isblob(reader, p).unwrap_or(false))
                    }) {
                        reader.skip(at_off(z, 4, "in-context body skip")?);
                        blob(reader)?;
                    }
                    if let Some(next) = reader
                        .p
                        .checked_add(IN_CONTEXT_TAIL_REACH)
                        .and_then(|reach| (reader.p..reach).find(|&q| objat(reader, q)))
                    {
                        reader.jump(next)?;
                    }
                }
                solid
            } else {
                Ptr::Null
            };
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("context", V::from(context)),
                ("lead", lead),
                ("frame", frame),
                ("body", body),
                ("words", words),
                ("solid", V::from(solid)),
            ]));
        }
        reader.restore(snapshot);
    }
    if !reader.st.mate && entry.is_obj() {
        // An optional version and a long zero run before the component transforms.
        let from = if isver(reader, at) {
            at_off(at, 4, "component transform offset")?
        } else {
            at
        };
        if let Some(start) = handle_transforms_after_zeros(reader, from) {
            reader.p = start;
            let mut n = cseh_transforms(reader)?;
            n.set("entry", V::from(entry));
            return Ok(n);
        }
    }
    if !reader.st.mate
        && entry.is_obj()
        && isver(reader, at)
        && off(at, 4).is_some_and(|p| {
            super::feature::component_transform::component_transforms_at(reader, p)
        })
    {
        // The version before the component transforms.
        reader.p = at_off(at, 4, "component transform offset")?;
    }
    if (!reader.st.mate || (me == "moLineRef_w" && entry.obj_class() == Some("moCompFace_c")))
        && entry.is_obj()
        && super::feature::component_transform::component_transforms_at(reader, reader.p)
    {
        let handle_tail =
            super::feature::component_transform::component_transform_pair_end(reader, reader.p)
                .is_some_and(|end| handle_tail_at(reader, end));
        if handle_tail {
            let mut n = cseh_transforms(reader)?;
            n.set("entry", V::from(entry));
            return Ok(n);
        }
        if let Some(mark) = (me == "moCircleRef_w" && entry.obj_class() == Some("moCompEdge_c"))
            .then(|| {
                super::feature::component_transform::component_transform_pair_end(reader, reader.p)
            })
            .flatten()
            .and_then(|from| edge_circle_mark(reader, from))
        {
            let mut n = super::feature::component_transform::component_transform_pair(reader)?;
            let handle_len = sub_at(mark, reader.p, "edge circle handle len")?;
            n.set(
                "handle",
                V::Bytes(reader.slice(reader.p, handle_len).to_vec()),
            );
            reader.p = mark;
            let (circle, flag) = edge_circle(reader)?;
            reader.expect_zeros(4, "edge circle u32 0")?;
            n.set("entry", V::from(entry));
            n.set("circle", circle);
            n.set("flag", V::from(flag));
            return Ok(n);
        }
        let mut n = super::feature::component_transform::component_transforms(reader)?;
        n.set("entry", V::from(entry));
        return Ok(n);
    }
    let eclass = entry.obj_class().map(str::to_owned);
    let eclass = eclass.as_deref();
    if (reader.st.sk.byref() || reader.st.core.framed)
        && me == "moCircleRef_w"
        && eclass == Some("moCompSketchEntHandle_c")
        && arc_circle_at(reader, reader.p)
    {
        // A plane reference to a sketch arc: the arc's circle after its parameter range.
        let (circle, flag) = arc_circle(reader)?;
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("circle", circle),
            ("flag", V::from(flag)),
        ]));
    }
    if in_extent && me == "moSingleFaceRef_w" && eclass == Some("moCompFace_c") {
        if let Some((values, words)) = extent_face_box(reader, at) {
            if let Some(name_at) = words
                .checked_add(12)
                .and_then(|words_12| reader.string_after_zeros(words_12, LINE_NAME_LEAD))
            {
                // The face's handle block, its parameter box (four f64), three u32 and the face's
                // name.
                reader.p = values;
                let bounds = f64s(reader, 4)?;
                let ids = (0..3)
                    .map(|_| reader.u32().map(V::from))
                    .collect::<Res<Vec<_>>>()?;
                reader.p = name_at;
                let name = reader.cstring()?;
                return Ok(V::map([
                    ("entry", V::from(entry)),
                    ("bounds", bounds),
                    ("words", V::List(ids)),
                    ("name", V::Str(name)),
                ]));
            }
        }
    }
    let entity_line = in_extent && eclass == Some("moCompSketchEntHandle_c");
    if me == "moLineRef_w" && (eclass == Some("moCompRefPlane_c") || entity_line) {
        let from = at
            .checked_sub(PLANE_LINE_HANDLE + 8)
            .ok_or_else(|| bad(format!("plane line reference at +{at}")))?;
        let reach = at_off(at, PLANE_LINE_REACH, "plane line reach")?;
        if let Some(run) = line_handle_in(reader, from..reach) {
            // Words, the handle block, the line's range and geometry and its direction block.
            let word_len = run
                .max(at)
                .checked_sub(at)
                .ok_or_else(|| bad("plane line words len"))?;
            let words = reader.slice(at, word_len).to_vec();
            let from = reader.p;
            reader.p = at_off(run, PLANE_LINE_HANDLE, "plane line handle")?;
            let range = f64s(reader, 2)?;
            let geometry = f64s(reader, 6)?;
            let end = reader.p;
            if entity_line {
                if let Some(name_at) = reader.string_after_zeros(end, LINE_NAME_LEAD) {
                    // Zero bytes and the entity's name after its geometry.
                    reader.p = name_at;
                    let name = reader.cstring()?;
                    return Ok(V::map([
                        ("entry", V::from(entry)),
                        ("words", V::Bytes(words)),
                        ("range", range),
                        ("geometry", geometry),
                        ("name", V::Str(name)),
                    ]));
                }
            }
            let direction = if entity_line {
                reader.attempt(line_direction)?
            } else {
                Ok(line_direction(reader)?)
            };
            match direction {
                Ok(direction) => {
                    return Ok(V::map([
                        ("entry", V::from(entry)),
                        ("words", V::Bytes(words)),
                        ("range", range),
                        ("geometry", geometry),
                        ("direction", direction),
                    ]));
                }
                Err(_) => reader.p = from,
            }
        }
    }
    if me == "moLoftSynchRef_c" && eclass == Some("moCompEdge_c") {
        let reach = at_off(at, SYNCH_EDGE_REACH, "synch edge reach")?;
        if let Some(run) = (at..reach)
            .take_while(|&q| !objat(reader, q))
            .find(|&q| synch_edge_handle_at(reader, q))
        {
            // Words, then the edge's handle block with its point, a value and ten values.
            let word_len = sub_at(run, at, "synch edge words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, 12, "synch edge ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, SYNCH_EDGE_POINT_AT, "synch edge point")?;
            let point = f64s(reader, 3)?;
            let value = reader.f64()?;
            reader.p = at_off(run, SYNCH_EDGE_VALUES_AT, "synch edge values")?;
            let values = f64s(reader, SYNCH_EDGE_VALUES)?;
            reader.skip(4);
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
                ("point", point),
                ("value", V::from(value)),
                ("values", values),
            ]));
        }
    }
    if matches!(me.as_str(), "moLoftSynchRef_c" | "moGeneralCurveRef_w")
        && eclass == Some("moCompEntGroup_c")
    {
        // Words and further component objects, then the group's handle block with its four
        // values, u32 `1` and an identifier.
        let snapshot = reader.snapshot();
        let mut members = Vec::new();
        let mut q = at;
        let mut found = None;
        let reach = at_off(at, SYNCH_GROUP_REACH, "synch group reach")?;
        while q < reach {
            if me == "moLoftSynchRef_c" && synch_group_handle_at(reader, q) {
                found = Some(q);
                break;
            }
            if let Some(end) = synch_group_box_end(reader, q) {
                // The handle block with the box form: its values end the reference; the owner's
                // block reads the words after them.
                let word_len = sub_at(q, at, "synch group words")?;
                let words = reader.slice(at, word_len).to_vec();
                reader.p = end;
                return Ok(V::map([
                    ("entry", V::from(entry)),
                    ("members", V::List(members)),
                    ("words", V::Bytes(words)),
                ]));
            }
            if objat(reader, q)
                && reader
                    .tagged_class_at(q)
                    .is_some_and(|c| c.starts_with("moComp"))
            {
                reader.p = q;
                let Ok(member) = reader.ptr(None) else {
                    break;
                };
                members.push(V::from(member));
                q = reader.p;
            } else {
                q = at_off(q, 1, "synch group step")?;
            }
        }
        if found.is_none() {
            reader.restore(snapshot);
        }
        if let Some(run) = found {
            let word_len = sub_at(run, at, "synch group words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, 16, "synch group version")?;
            let version = reader.u32()?;
            reader.p = at_off(run, SYNCH_GROUP_VALUES_AT, "synch group values")?;
            let point = f64s(reader, SYNCH_GROUP_VALUES)?;
            reader.skip(4);
            let id = reader.u32()?;
            reader.p = at_off(run, SYNCH_GROUP_HANDLE, "synch group handle")?;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("members", V::List(members)),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
                ("point", point),
                ("id", V::from(id)),
            ]));
        }
    }
    if me == "moGeneralCurveRef_w" && eclass == Some("moCompEdge_c") {
        let edge_scale_at = |scale: usize| {
            reader.pf64(scale).is_ok_and(|v| v == 1.0)
                && off(scale, 8).is_some_and(|p| reader.byte(p).is_ok_and(|b| b <= 1))
                && off(scale, 9).is_some_and(|p| reader.ffs(p, 8))
        };
        let face_reach = at_off(at, FACE_HANDLE_REACH, "curve edge reach")?;
        if let Some(run) = reader.find(&M12345[..8], at, face_reach).filter(|&run| {
            let Some(scale) = run.checked_add(CURVE_EDGE_SCALE_AT) else {
                return false;
            };
            !off(run, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
                && off(run, 8).is_some_and(|p| reader.zeros(p, 4))
                && off(run, 16)
                    .is_some_and(|p| sub(scale, p).is_some_and(|len| reader.zeros(p, len)))
                && edge_scale_at(scale)
                && off(scale, 17).is_some_and(|p| reader.zeros(p, CURVE_EDGE_TAIL_ZEROS))
                && off(scale, 17 + CURVE_EDGE_TAIL_ZEROS).is_some_and(|p| objat(reader, p))
        }) {
            // The edge's handle block with two i32 -12345, zero bytes, f64 `1`, a flag byte, two
            // i32 `-1` and zero bytes before the next object.
            reader.p = at_off(run, 12, "curve edge ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, CURVE_EDGE_SCALE_AT, "curve edge scale")?;
            let scale = reader.f64()?;
            let flag = reader.u8()?;
            reader.skip(8 + CURVE_EDGE_TAIL_ZEROS);
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("version", V::from(version)),
                ("scale", V::from(scale)),
                ("flag", V::from(flag)),
            ]));
        }
        let reach = (at..face_reach)
            .find(|&q| objat(reader, q))
            .unwrap_or(face_reach);
        if let Some(run) = reader.find(&M12345, at, reach).filter(|&run| {
            let Some(scale) = run.checked_add(CURVE_EDGE_LONG_SCALE_AT) else {
                return false;
            };
            three_sentinel_head_at(reader, run)
                && sub(scale, 8).is_some_and(|p| reader.zeros(p, 8))
                && edge_scale_at(scale)
        }) {
            // The edge's handle block with three i32 -12345, u32 `0`, the version and zero bytes;
            // its owner reads the f64 `1` and what follows.
            let word_len = sub_at(run, at, "curve edge words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, CURVE_EDGE_LONG_VERSION_AT, "curve edge long ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, CURVE_EDGE_LONG_SCALE_AT, "curve edge long scale")?;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
            ]));
        }
        if let Some(block) = curve_body_block_at(reader, at) {
            // Zero bytes, the edge's handle block with three i32 -12345, f64 `1`, a byte `1`, the
            // curve's compressed body, and two i32 `-1` and six zero bytes.
            reader.p = at_off(block, CURVE_BODY_ID_AT, "curve body id")?;
            let id = reader.u32()?;
            reader.p = at_off(block, CURVE_BODY_VERSION_AT, "curve body ver")?;
            let version = reader.u32()?;
            reader.p = at_off(block, CURVE_BODY_AT, "curve body")?;
            let body = blob(reader)?;
            if reader.ffs(reader.p, 8)
                && off(reader.p, 8).is_some_and(|p| reader.zeros(p, CURVE_FLAG_TAIL_ZEROS))
            {
                // Two i32 `-1` and six zero bytes after the body.
                reader.skip(8 + CURVE_FLAG_TAIL_ZEROS);
            }
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("id", V::from(id)),
                ("version", V::from(version)),
                ("body", body),
            ]));
        }
    }
    if reader.st.mate
        && eclass == Some("moCompReferenceCurve_c")
        && entry
            .value()
            .is_some_and(|value| value.get("faceted").truthy() || value.get("component").truthy())
        && me == "moCircleRef_w"
    {
        let circle = f64s(reader, EDGE_CIRCLE_VALUES)?;
        reader.expect_bytes(&[1, 0, 0, 0], "mate circle u32 1")?;
        return Ok(V::map([("entry", V::from(entry)), ("circle", circle)]));
    }
    if me == "moCircleRef_w" && eclass == Some("moCompEdge_c") && !reader.st.mate {
        let reach = at
            .checked_add(const { FACE_HANDLE_REACH + M12345.len() })
            .ok_or_else(|| bad("circle edge reach"))?;
        if let Some(run) = reader.find(&M12345, at, reach).filter(|&run| {
            three_sentinel_head_at(reader, run)
                && off(run, sentinel_box::BOX)
                    .is_some_and(|p| arc_range_before_circle_at(reader, p))
        }) {
            // The edge's handle block with three i32 -12345, its parameter range and its circle.
            reader.p = at_off(run, sentinel_box::BOX, "circle edge box")?;
            let range = f64s(reader, 2)?;
            let (circle, flag) = arc_circle(reader)?;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("range", range),
                ("circle", circle),
                ("flag", V::from(flag)),
            ]));
        }
    }
    if me == "moCircleRef_w" && eclass == Some("moCompEdge_c") {
        if let Some(gap) = (0..EDGE_CIRCLE_GAP).find(|&k| {
            off(at, k).is_some_and(|p| {
                super::feature::isblob(reader, p).unwrap_or(false)
                    && off(p, 10).is_some_and(|q| reader.eq(q, &super::feature::BLOB_MARK))
            })
        }) {
            reader.p = at_off(at, gap, "circle edge blob")?;
            blob(reader)?;
            let (circle, flag) = edge_circle(reader)?;
            let mut direction = Vec::new();
            if reader.eq(reader.p, &[0, 0]) {
                // u16 `0` and no direction.
                reader.skip(2);
            } else {
                reader.expect_bytes(&[1, 0], "mate edge circle u16 1")?;
                for _ in 0..3 {
                    direction.push(V::from(reader.f64()?));
                }
            }
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("circle", circle),
                ("flag", V::from(flag)),
                ("direction", V::List(direction)),
            ]));
        }
    }
    if reader.st.mate && selection_head(reader, at) {
        reader.p = at;
        return super::ctx::mateselection(reader, &me, entry);
    }
    if let Some(start) = mate_selection_start(reader, at).filter(|_| reader.st.mate) {
        reader.p = at_off(start, 2, "mate selection start")?;
        return super::ctx::mateselection(reader, &me, entry);
    }
    if eclass == Some("moCompSilhVertex_c")
        && (1..=16).contains(&reader.pu32(at)?)
        && (1..=8).contains(&reader.pu32(at_off(at, 20, "silh vertex")?)?)
    {
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        reader.skip(4);
        if reader.zeros(reader.p, 4)
            && off(reader.p, 4).is_some_and(|p| {
                isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false)
            })
        {
            reader.skip(4);
            reader.ptr(None)?;
            if reader.zeros(reader.p, 14) && off(reader.p, 14).is_some_and(|p| objat(reader, p)) {
                // Fourteen zero bytes and no i32 `-1`.
                reader.skip(14);
            } else {
                let mut tail = zeros12_then(&[0xff; 4]);
                tail.extend_from_slice(&[0, 0]);
                reader.expect_bytes(&tail, "silhouette vertex context tail")?;
            }
            let bk = reader.ptr(None)?;
            let nm = entname(reader)?;
            return Ok(V::List(vec![
                V::from(entry),
                V::List(first),
                V::from(bk),
                nm,
            ]));
        }
        reader.expect_zeros(10, "silhouette vertex 10 zero")?;
        reader.u32()?;
        reader.expect_zeros(4, "silhouette vertex u32 0")?;
        reader.u32()?;
        reader.expect_zeros(4, "silhouette vertex u32 0")?;
        if reader.eq(reader.p, &M12345[..8])
            && !off(reader.p, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
            && off(reader.p, 8).is_some_and(|p| reader.zeros(p, 4))
        {
            // Two i32 `-12345` in place of three.
            reader.skip(12);
            version_tail(reader)?;
        } else {
            handle_run(reader)?;
        }
        reader.expect_zeros(2, "silhouette vertex u16 0")?;
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![
            V::from(entry),
            V::List(first),
            V::from(bk),
            nm,
        ]));
    }
    if eclass == Some("moCompSilhEdge_c") && (1..=16).contains(&reader.pu32(at)?) {
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        // The low bytes of the block's first field, and of the context component's tag, can be
        // zero, so that they start inside the run.
        let run = reader
            .p
            .checked_add(reader.zero_run(reader.p, SILHOUETTE_ZEROS))
            .ok_or_else(|| bad("silhouette zero run"))?;
        reader.p = (reader.p..=run)
            .rev()
            .find(|&q| {
                off(q, 16).is_some_and(|p| reader.eq(p, &M12345[..8]))
                    || isclass(reader, q, &["moContextChainComponent_c"]).unwrap_or(false)
            })
            .unwrap_or(run);
        if off(reader.p, 16).is_some_and(|p| reader.eq(p, &M12345))
            && !reader.eq(reader.p, &[1, 0, 0, 0])
        {
            reader.skip(16);
            handle_run(reader)?;
            let closed = sub(reader.p, 4).is_some_and(|p| reader.ffs(p, 4));
            if closed
                && reader.zeros(reader.p, 2)
                && off(reader.p, 2).is_some_and(|p| objat(reader, p))
            {
                // Two zero bytes after the i32 `-1`, then the backed-up geometry.
                reader.skip(2);
                let mut geometry = Vec::new();
                while backed_geometry_at(reader, reader.p) {
                    geometry.push(V::from(reader.ptr(None)?));
                }
                let nm =
                    if let Some(name) = reader.string_after_zeros(reader.p, SILHOUETTE_NAME_LEAD) {
                        reader.p = name;
                        V::Str(reader.cstring()?)
                    } else {
                        V::None
                    };
                return Ok(V::List(vec![
                    V::from(entry),
                    V::List(first),
                    nm,
                    V::List(geometry),
                ]));
            }
            reader.expect_zeros(SILHOUETTE_NAME_ZEROS, "silhouette zero bytes")?;
            let named = reader.eq(reader.p, &STRING_MARKER);
            if !closed && !named {
                return Err(bad(format!("silhouette name at +{}", reader.p)));
            }
            let nm = if named {
                V::Str(reader.cstring()?)
            } else {
                V::None
            };
            return Ok(V::List(vec![V::from(entry), V::List(first), nm]));
        }
        if let Some(end) = [50_usize, 54].into_iter().find(|&end| {
            off(reader.p, 16).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(reader.p, 24).is_some_and(|p| reader.zeros(p, 4))
                && end
                    .checked_sub(32)
                    .and_then(|len| reader.p.checked_add(32).map(|p| reader.zeros(p, len)))
                    .unwrap_or(false)
                && off(reader.p, end).is_some_and(|p| reader.eq(p, &STRING_MARKER))
        }) {
            // The 50- or 54-byte handle tail: sixteen bytes, two i32 -12345, u32 0, the
            // version and eighteen or 22 zero bytes before the name.
            reader.skip(end);
            let nm = V::Str(reader.cstring()?);
            return Ok(V::List(vec![V::from(entry), V::List(first), nm]));
        }
        if isclass(reader, reader.p, &["moContextChainComponent_c"])? {
            // The silhouette of another part: its context component, then the version and the name.
            let context = reader.ptr(None)?;
            let Some(at) = versioned_name_at(reader, reader.p) else {
                return Err(bad("silhouette context tail"));
            };
            reader.p = at;
            let nm = V::Str(reader.cstring()?);
            return Ok(V::List(vec![
                V::from(entry),
                V::List(first),
                V::from(context),
                nm,
            ]));
        }
        reader.expect_bytes(&[1, 0, 0, 0], "silhouette u32 1")?;
        frame(reader, "silhouette frame")?;
        reader.expect_bytes(&[0], "silhouette u8 0")?;
        let kind = cseh_tail(reader, true)?;
        return Ok(V::List(vec![V::from(entry), V::List(first), kind]));
    }
    let zeros_ = reader.zero_run(at, CSEH_ZEROS);
    if me == "moEndPointRef_w" && zeros_ >= 2 {
        if let Some(z_at) = at.checked_add(zeros_) {
            if reader.eq(z_at, &[1, 0])
                && off(z_at, 2).is_some_and(|p| {
                    isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false)
                })
                && sub(z_at, 1).is_some_and(|p| reader.byte(p).ok() == Some(0))
            {
                reader.p = at_off(z_at, 2, "end point context")?;
                reader.ptr(None)?;
                reader.expect_zeros(12, "end point 12 zero")?;
                if reader.eq(reader.p, &[0xff, 0xff, 0xff, 0xff]) {
                    reader.skip(4); // an i32 -1 before the point (1 part)
                }
                let pt = f64s(reader, 3)?;
                let fr = reader.f64()?;
                if !(0.0..=1.0).contains(&fr) {
                    return Err(bad("end point fraction"));
                }
                reader.expect_bytes(&[0, 0], "end point u16 0")?;
                return Ok(V::List(vec![V::from(entry), pt]));
            }
        }
    }
    if let Some(block) = at.checked_add(zeros_).filter(|&block| {
        me == "moEndPointRef_w"
            && zeros_ >= 2
            && reader.eq(block, &[1, 0, 0, 0, 0, 0, 0, 0])
            && off(block, 12).is_some_and(|p| reader.zeros(p, 12))
            && off(block, END_POINT_RUN_AT).is_some_and(|p| three_sentinel_head_at(reader, p))
    }) {
        // The edge's handle block in place of a context chain; i32 `-1` can follow its twelve zero
        // bytes.
        reader.p = at_off(block, 8, "end point id")?;
        let id = reader.u32()?;
        reader.p = at_off(block, END_POINT_RUN_AT + 16, "end point ver")?;
        let version = reader.u32()?;
        reader.skip(12);
        if reader.ffs(reader.p, 4) {
            reader.skip(4);
        }
        let pt = f64s(reader, 3)?;
        let fr = reader.f64()?;
        if !(0.0..=1.0).contains(&fr) {
            return Err(bad("end point fraction"));
        }
        reader.expect_zeros(4, "end point u32 0")?;
        return Ok(V::List(vec![
            V::from(entry),
            pt,
            V::from(fr),
            V::from(id),
            V::from(version),
        ]));
    }
    if reader.st.sk.byref()
        && reader.zeros(at, 62)
        && off(at, 62).is_some_and(|p| reader.eq(p, &[1, 0]))
        && off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345))
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if reader.zeros(at, 64)
        && (off(at, 64).is_some_and(|p| iscomp(reader, p).unwrap_or(false))
            || off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345))
            || (off(at, 66 + 32).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 66 + 36).is_some_and(|p| isver(reader, p)))
            || (off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(at, 66 + 32).is_some_and(|p| handle_version(reader, p)))
            || (off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(at, 66 + 28).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 66 + 32).is_some_and(|p| reader.zeros(p, HANDLE_ZERO_VERSION_TAIL))
                && off(at, 66 + 32 + HANDLE_ZERO_VERSION_TAIL)
                    .is_some_and(|p| !reader.zeros(p, 4)))
            || (eclass == Some("moCompEdge_c")
                && off(at, 66).is_some_and(|p| named_zero_version_block(reader, p)))
            || (eclass == Some("moCompEdge_c")
                && off(at, 66).is_some_and(|p| named_words_block(reader, p))))
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    // Before 10000 the handle block of a component with a name stands four bytes nearer.
    if before_named_string(reader)
        && reader.zeros(at, 64)
        && ((off(at, SHORT_BLOCK_PAIR_AT).is_some_and(|p| reader.eq(p, &M12345[..8]))
            && (off(at, SHORT_BLOCK_VERSION_AT).is_some_and(|p| isver(reader, p))
                || (eclass == Some("moCompEdge_c")
                    && off(at, SHORT_BLOCK_PAIR_AT - named_handle::FIRST_SENTINEL)
                        .is_some_and(|p| named_zero_version_block(reader, p)))))
            || (eclass == Some("moCompEdge_c")
                && off(at, SHORT_BLOCK_PAIR_AT - two_word::FIRST_WORD)
                    .is_some_and(|p| named_words_block(reader, p))))
    {
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if before_named_string(reader)
        && eclass == Some("moCompEdge_c")
        && reader.zeros(at, edge_lead_narrow::LEN)
        && off(at, edge_lead_narrow::LEN)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        // Before 10000 the second context component of an edge follows the narrow edge context
        // lead.
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    let context_lead = if eclass != Some("moCompVertex_c") {
        None
    } else if reader.zeros(at, 4)
        && off(at, 4)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        Some(4)
    } else if before_named_string(reader) && isclass(reader, at, &["moContextChainComponent_c"])? {
        // Before 10000 the context component follows the vertex's reference at once.
        Some(0)
    } else {
        None
    };
    if let Some(lead) = context_lead {
        reader.skip(lead);
        let context = reader.ptr(None)?;
        // A form B component ends with its handle block's version; zero bytes and the name
        // follow, and no backed-up point.
        if let Some(tail) = reader.p.checked_sub(name_tail::ZEROS).filter(|&tail| {
            context
                .value()
                .is_some_and(|value| value.get("form").as_str() == Some("B"))
                && isver(reader, tail)
                && reader.zeros(reader.p, name_tail::LEN - name_tail::ZEROS)
                && off(tail, name_tail::LEN).is_some_and(|p| reader.eq(p, &STRING_MARKER))
        }) {
            reader.p = at_off(tail, name_tail::LEN, "vertex name tail")?;
            let nm = V::Str(reader.cstring()?);
            return Ok(V::List(vec![V::from(entry), V::None, nm]));
        }
        if reader.zeros(reader.p, 14) && off(reader.p, 14).is_some_and(|p| objat(reader, p)) {
            reader.skip(14);
        } else {
            let mut x_value = zeros12_then(&[0xff; 4]);
            x_value.extend_from_slice(&[0, 0]);
            reader.expect_bytes(&x_value, "vertex context tail")?;
        }
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![V::from(entry), V::from(bk), nm]));
    }
    // `blk = r.b[q+6:q+64]`: its offsets below are `blk + i`.
    let vertex_block = vertex_handle_len(reader, at).filter(|_| eclass == Some("moCompVertex_c"));
    if let Some(len) = vertex_block {
        reader.skip(len);
        let nm = if reader.eq(reader.p, &STRING_MARKER) {
            V::Str(reader.cstring()?)
        } else {
            V::None
        };
        return Ok(V::List(vec![V::from(entry), V::None, nm]));
    }
    // A vertex or face with a name writes its handle block without the trailing zero bytes, so that
    // the name follows it at once; before 10000 the block stands four bytes nearer.
    let block = at
        .checked_add(NAMED_VERTEX_LEAD)
        .and_then(|p| {
            p.checked_sub(if before_named_string(reader) {
                NAMED_VERTEX_NEAR
            } else {
                0
            })
        })
        .ok_or_else(|| bad("named vertex block"))?;
    let name_at = block
        .checked_add(named_block_len(reader))
        .ok_or_else(|| bad("named vertex name"))?;
    let sentinels = || {
        // Below `swVersion` 9000 the block lacks the four bytes the later form leads with.
        let (sentinels, pair, reserved, reserved_word, version, tail) = if before_handle_gap(reader)
        {
            let lead = NAMED_HANDLE_EARLY_LEAD;
            (
                lead + named_handle_9000::SENTINELS,
                &named_handle_9000::SENTINELS_VALUE[..],
                lead + named_handle_9000::RESERVED,
                named_handle_9000::RESERVED_VALUE,
                lead + named_handle_9000::VERSION,
                lead + named_handle_9000::TAIL,
            )
        } else {
            (
                named_handle::FIRST_SENTINEL,
                &M12345[..8],
                named_handle::RESERVED,
                named_handle::RESERVED_VALUE,
                named_handle::VERSION,
                named_handle::TAIL,
            )
        };
        // A tail that starts past the name, or an offset that does not fit, is not this block.
        let Some(tail_at) = block.checked_add(tail) else {
            return false;
        };
        let Some(zero_tail) = name_at.checked_sub(tail_at) else {
            return false;
        };
        let Some(sentinels_at) = block.checked_add(sentinels) else {
            return false;
        };
        let Some(reserved_at) = block.checked_add(reserved) else {
            return false;
        };
        let Some(version_at) = block.checked_add(version) else {
            return false;
        };
        let Some(ver_zeros) = tail.checked_sub(version) else {
            return false;
        };
        reader.eq(sentinels_at, pair)
            && reader
                .pu32(reserved_at)
                .is_ok_and(|word| word == reserved_word)
            && (reader.zeros(version_at, ver_zeros) || isver(reader, version_at))
            && reader.zeros(tail_at, zero_tail)
            && reader.eq(name_at, &STRING_MARKER)
    };
    let named_len = if sentinels() {
        Some(sub_at(name_at, block, "named len")?)
    } else {
        named_words_block(reader, block).then_some(named_block_len(reader))
    };
    if let Some(len) = named_len.filter(|_| {
        (eclass == Some("moCompVertex_c") || (in_extent && eclass == Some("moCompFace_c")))
            && reader.zeros(at, NAMED_VERTEX_LEAD)
    }) {
        reader.p = at_off(block, len, "named block end")?;
        let nm = V::Str(reader.cstring()?);
        return Ok(V::List(vec![V::from(entry), V::None, nm]));
    }
    if eclass == Some("moCompVertex_c")
        && reader.zeros(at, 6)
        && (off(at, 6 + 20).is_some_and(|p| reader.eq(p, &M12345))
            || (off(at, 6 + 32).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 6 + 36).is_some_and(|p| isver(reader, p))))
    {
        reader.skip(6);
        let at = at_off(reader.p, 40, "vertex block")?;
        let word = reader.pu16(at_off(at, 14, "vertex word")?)?;
        reader.skip(if reader.zeros(at, 14) && tagword(word) {
            54
        } else {
            58
        });
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![V::from(entry), V::from(bk), nm]));
    }
    if eclass == Some("moCompFace_c")
        && reader.zeros(at, 4)
        && off(at, 4)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        reader.skip(4);
        let chain = reader.ptr(None)?;
        let mut tail = zeros12_then(&[0xff; 4]);
        tail.extend_from_slice(&[0, 0]);
        if !reader.eq(reader.p, &tail)
            || !reader
                .p
                .checked_add(tail.len())
                .is_some_and(|p| objat(reader, p))
        {
            return Ok(V::List(vec![V::from(entry), V::from(chain)]));
        }
        reader.skip(tail.len());
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![
            V::from(entry),
            V::from(chain),
            V::from(bk),
            nm,
        ]));
    }
    if eclass == Some("moCompFace_c") {
        let boxed = |box_at: usize| {
            reader.pf64(box_at).is_ok_and(|v| v == -1.0)
                && off(box_at, 32).is_some_and(|p| reader.zeros(p, 4))
                && ((off(box_at, 44).is_some_and(|p| reader.zeros(p, 2))
                    && off(box_at, FACE_BOX_TAIL).is_some_and(|p| {
                        objat(reader, p)
                            || matches!(
                                reader.back_ref_class(p),
                                Some("moSolidRef_w" | "moConstSurfRef_w")
                            )
                    }))
                    || off(box_at, FACE_BOX_TAIL - 2).is_some_and(|p| objat(reader, p))
                    || (off(box_at, 44).is_some_and(|p| reader.zeros(p, 2))
                        && off(box_at, FACE_BOX_TAIL + 4).is_some_and(|p| objat(reader, p))))
        };
        let reach = at_off(at, FACE_HANDLE_REACH, "face handle reach")?;
        let three = reader
            .find(&M12345, at, reach)
            .filter(|&run| {
                three_sentinel_head_at(reader, run) && off(run, FACE_BOX_LEAD).is_some_and(boxed)
            })
            .and_then(|run| run.checked_add(FACE_BOX_LEAD));
        let two = || {
            reader
                .find(&M12345[..8], at, reach)
                .filter(|&run| {
                    !off(run, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
                        && off(run, 8).is_some_and(|p| reader.zeros(p, 4))
                        && off(run, 16).is_some_and(|p| reader.zeros(p, FACE_TWO_RUN_ZEROS))
                        && off(run, FACE_TWO_RUN_BOX_LEAD).is_some_and(boxed)
                })
                .and_then(|run| run.checked_add(FACE_TWO_RUN_BOX_LEAD))
        };
        let words = || {
            // Three u32 in place of the -12345 run.
            (at..reach)
                .find(|&run| {
                    off(run, 12).is_some_and(|p| reader.zeros(p, 4))
                        && off(run, 16).is_some_and(|p| isver(reader, p))
                        && off(run, 20).is_some_and(|p| reader.zeros(p, 12))
                        && off(run, FACE_BOX_LEAD).is_some_and(boxed)
                })
                .and_then(|run| run.checked_add(FACE_BOX_LEAD))
        };
        if let Some(box_at) = three.or_else(two).or_else(words) {
            // The face's handle block with its box and no i32 `-1`, then u32
            // `0`, two u32 and u16 `0` (absent before a declaration).
            reader.p = box_at;
            let frame = f64s(reader, 4)?;
            reader.skip(4);
            let mut words = vec![V::from(reader.u32()?), V::from(reader.u32()?)];
            if objat(reader, reader.p) {
            } else if reader.zeros(reader.p, 2)
                && off(reader.p, 2).is_some_and(|p| !objat(reader, p))
                && off(reader.p, 6).is_some_and(|p| objat(reader, p))
            {
                // u16 `0` and a third u32.
                reader.skip(2);
                words.push(V::from(reader.u32()?));
            } else {
                reader.skip(2);
            }
            let words = V::List(words);
            let body = if isclass(reader, reader.p, &["moSolidRef_w"])? {
                let body = reader.ptr(None)?;
                super::feature::body_selector(reader)?;
                super::endspec::up_to_body_handle(reader)?;
                body
            } else if matches!(
                reader.back_ref_class(reader.p),
                Some("moSolidRef_w" | "moConstSurfRef_w")
            ) {
                // A solid or surface body written earlier: its back-reference and u16 `0`.
                let body = reader.ptr(None)?;
                reader.expect_zeros(2, "face body reference u16 0")?;
                body
            } else {
                Ptr::Null
            };
            return Ok(V::List(vec![V::from(entry), frame, words, V::from(body)]));
        }
    }
    if !in_extent
        && matches!(me.as_str(), "moSingleFaceRef_w" | "moConstSurfRef_w")
        && matches!(eclass, Some("moCompFace_c" | "moCompSurfaceBody_c"))
    {
        let reach = at_off(at, FACE_HANDLE_REACH, "bare face reach")?;
        let bare = reader
            .find(&M12345, at, reach)
            .filter(|&run| {
                three_sentinel_head_at(reader, run)
                    && off(run, FACE_BOX_LEAD).is_some_and(|p| !reader.zeros(p, 4))
            })
            .and_then(|run| {
                run.checked_add(FACE_BOX_LEAD + 4)
                    .and_then(|p| object_after_zeros(reader, p, FACE_BARE_TAIL_ZEROS))
                    .map(|next| (run, next))
            });
        if let Some((run, next)) = bare {
            // The face's handle block (of a face or a surface body) with an identifier in place
            // of the box, then zero bytes up to the next object.
            let word_len = sub_at(run, at, "bare face words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, FACE_BOX_LEAD, "bare face id")?;
            let id = reader.u32()?;
            reader.p = next;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("words", V::Bytes(words)),
                ("id", V::from(id)),
            ]));
        }
    }
    if eclass == Some("moCompFace_c")
        && off(at, FACE_ENTITY_BLOCK - 6)
            .is_some_and(|p| reader.eq(p, &[0xff, 0xff, 0xff, 0xff, 0, 0]))
        && off(at, FACE_ENTITY_BLOCK).is_some_and(|p| objat(reader, p))
    {
        reader.skip(FACE_ENTITY_BLOCK);
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![V::from(entry), V::from(bk), nm]));
    }
    // The block can follow zero bytes, the version and eight or twelve zero bytes.
    let block_at = (0..=SUPPORT_VERSION_LEAD)
        .flat_map(|k| [(k, SUPPORT_VERSION_ZEROS), (k, BODY_BLOCK_VERSION_ZEROS)])
        .find(|&(k, z)| {
            reader.zeros(at, k)
                && off(at, k).is_some_and(|p| isver(reader, p))
                && at
                    .checked_add(k)
                    .and_then(|p| p.checked_add(4))
                    .is_some_and(|p| reader.zeros(p, z))
                && at
                    .checked_add(k)
                    .and_then(|p| p.checked_add(4)?.checked_add(z))
                    .is_some_and(|p| body_handle_block(reader, p).is_some())
        })
        .and_then(|(k, z)| at.checked_add(k)?.checked_add(4)?.checked_add(z))
        .unwrap_or(at);
    let block = body_handle_block(reader, block_at).and_then(|second| {
        let word_end = second.checked_add(BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD + 4)?;
        [BODY_HANDLE_TAIL_ZEROS, BODY_HANDLE_SHORT_TAIL_ZEROS]
            .into_iter()
            .find(|&z| {
                eclass == Some("moCompSurfaceBody_c")
                    && reader.zeros(word_end, z)
                    && off(word_end, z)
                        .is_some_and(|p| objat(reader, p) || reader.eq(p, &[0xff, 0xff]))
            })
            .map(|z| (second, z))
    });
    if let Some((second, tail_zeros)) = block {
        reader.p = block_at;
        let n = reader.u32()?;
        let mut ids = Vec::new();
        for _ in 0..n {
            ids.push(V::from(reader.u32()?));
        }
        reader.p = second;
        let id = reader.u32()?;
        reader.p = at_off(
            second,
            BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD,
            "surface body word",
        )?;
        let word = reader.u32()?;
        reader.skip(tail_zeros);
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("ids", V::List(ids)),
            ("id", V::from(id)),
            ("word", V::from(word)),
        ]));
    }
    if matches!(eclass, Some("moCompRefAxis_c" | "moCompRefPoint_c"))
        && !reader.st.mate
        && objat(reader, reader.p)
        && !isclass(reader, reader.p, NEXT_REFERENCES)?
    {
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(V::List(vec![V::from(entry), V::from(bk), nm]));
    }
    if matches!(me.as_str(), "moLoftSynchRef_c" | "moGeneralCurveRef_w")
        && eclass == Some("moCompEntGroup_c")
    {
        // The handle block stands before the next object.
        let group_reach = at_off(reader.p, GROUP_POINT_REACH, "group point reach")?;
        let reach = (reader.p..group_reach)
            .find(|&q| objat(reader, q))
            .unwrap_or(group_reach);
        if let Some(run) = reader.find(&M12345, reader.p, reach) {
            let start = reader.p;
            // The group's handle block (three i32 `-12345`, u32 `0` and the version), then its
            // point form.
            reader.p = at_off(run, GROUP_POINT_AFTER_RUN, "group point after run")?;
            if let Some(end) = [0_usize, 4].into_iter().find_map(|lead| {
                reader
                    .p
                    .checked_add(lead)
                    .and_then(|p| group_curve_end(reader, p))
            }) {
                // The curve's tail: zero bytes, f64 `1`, a flag byte, two i32 `-1` and zero bytes,
                // then i32 `-1`, u16 `0`, its parameter range and two f64 `-1`, and zero bytes up
                // to the next object.
                let word_len = sub_at(run, start, "group curve words")?;
                let words_before = reader.slice(start, word_len).to_vec();
                let range_at = end.range;
                reader.p = range_at;
                let range = f64s(reader, 2)?;
                reader.p = end.next;
                return Ok(V::map([
                    ("entry", V::from(entry)),
                    ("words", V::Bytes(words_before)),
                    ("range", range),
                ]));
            }
            if let Some((point_at, words, end)) = comp_profile_point_end(reader) {
                let word_len = sub_at(run, start, "group point words")?;
                let words_before = reader.slice(start, word_len).to_vec();
                reader.p = point_at;
                let point_bytes = sub_at(words, point_at, "group point len")?;
                let point = f64s(reader, point_bytes / 8)?;
                reader.p = at_off(words, 4, "group point word")?;
                let word = reader.u32()?;
                reader.p = end;
                return Ok(V::map([
                    ("entry", V::from(entry)),
                    ("words", V::Bytes(words_before)),
                    ("point", point),
                    ("word", V::from(word)),
                ]));
            }
            reader.p = start;
        }
    }
    if me == "moGeneralCurveRef_w"
        && reader.byte(reader.p).is_ok_and(|b| b <= 1)
        && off(reader.p, 1).is_some_and(|p| reader.ffs(p, 8))
        && off(reader.p, 9).is_some_and(|p| reader.zeros(p, CURVE_FLAG_TAIL_ZEROS))
        && off(reader.p, 9 + CURVE_FLAG_TAIL_ZEROS).is_some_and(|p| objat(reader, p))
    {
        // The curve's flag byte, two i32 `-1` and six zero bytes.
        let flag = reader.u8()?;
        reader.skip(8 + CURVE_FLAG_TAIL_ZEROS);
        return Ok(V::map([("entry", V::from(entry)), ("flag", V::from(flag))]));
    }
    if me == "moPointRef_w"
        && eclass == Some("moCompSketchEntHandle_c")
        && !objat(reader, reader.p)
        && off(reader.p, 24).is_some_and(|p| objat(reader, p))
        && (0..3).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| reader.p.checked_add(d))
                .is_some_and(|p| reader.pf64(p).is_ok_and(f64::is_finite))
        })
    {
        let point = f64s(reader, 3)?;
        return Ok(V::map([("entry", V::from(entry)), ("point", point)]));
    }
    if eclass == Some("moCompFace_c") && !reader.st.mate {
        if let Some((box_at, z)) = face_two_handle_box(reader, at) {
            // Words, i32 `-1`, u32 `0`, two i32 `-12345`, u32 `0`, a u32, eight zero bytes,
            // the face's box (four f64), u32 `0`, two u32, zero bytes and the name.
            let word_len = sub_at(box_at, at, "face two handle words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = box_at;
            let bounds = f64s(reader, 4)?;
            reader.skip(4);
            let ids = V::List(vec![V::from(reader.u32()?), V::from(reader.u32()?)]);
            let name = match z {
                Some(z) => {
                    reader.skip(z);
                    V::Str(reader.cstring()?)
                }
                None => V::None,
            };
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("words", V::Bytes(words)),
                ("bounds", bounds),
                ("ids", ids),
                ("name", name),
            ]));
        }
    }
    Ok(V::from(entry))
}

const FACE_TWO_HANDLE_BOX_LEAD: usize = 8;

/// The box of a face reference's two-handle form at `at` and the zero bytes from its two u32 to
/// the face's name (none when the next object or a counted name list follows them): words without `ff` bytes, i32 `-1`, u32 `0`, two i32 `-12345`, u32 `0`, a
/// u32 (the version or another word) and eight zero bytes before the box.
fn face_two_handle_box(reader: &Reader<'_>, at: usize) -> Option<(usize, Option<usize>)> {
    let reach = at.checked_add(EDGE_TWO_HANDLE_REACH)?;
    let run = reader.find(&M12345[..8], at, reach)?;
    let lead = run.checked_sub(8)?;
    if lead < at
        || reader.slice(at, lead.checked_sub(at)?).contains(&0xff)
        || !reader.ffs(lead, 4)
        || !off(lead, 4).is_some_and(|p| reader.zeros(p, 4))
        || !off(run, 8).is_some_and(|p| reader.zeros(p, 4))
        || !off(run, TWO_HANDLE_RUN + 4).is_some_and(|p| reader.zeros(p, FACE_TWO_HANDLE_BOX_LEAD))
    {
        return None;
    }
    let box_at = run.checked_add(TWO_HANDLE_RUN + 4 + FACE_TWO_HANDLE_BOX_LEAD)?;
    let words_end = box_at.checked_add(32 + 12)?;
    if !off(box_at, 32).is_some_and(|p| reader.zeros(p, 4)) {
        return None;
    }
    if objat(reader, words_end)
        || (reader.pu16(words_end).is_ok_and(|n| n != 0)
            && off(words_end, 2).is_some_and(|p| reader.eq(p, &STRING_MARKER)))
    {
        return Some((box_at, None));
    }
    reader
        .string_after_zeros(words_end, EDGE_TWO_HANDLE_NAME_LEAD)
        .and_then(|name| name.checked_sub(words_end).map(|d| (box_at, Some(d))))
}

const POINT_HANDLE_REACH: usize = 200;
/// The most zero bytes between a reference's entry and its handle block.
const CSEH_ZEROS: usize = 80;
const POINT_HANDLE_ZEROS: usize = 16;

/// Where a point reference's point starts after words without `ff` bytes and its handle block
/// (three i32 `-12345`, u32 `0` and the version), when the next object follows the point.
pub(crate) fn point_after_handle(r: &Reader<'_>) -> Option<usize> {
    let reach = r.p.checked_add(POINT_HANDLE_REACH)?;
    let run = r.find(&M12345, r.p, reach)?;
    if r.slice(r.p, run.checked_sub(r.p)?).contains(&0xff)
        || run.checked_add(M12345.len()).is_none_or(|p| !r.zeros(p, 4))
    {
        return None;
    }
    let after = run.checked_add(GROUP_POINT_AFTER_RUN)?;
    let end = after.checked_add(r.zero_run(after, POINT_HANDLE_ZEROS))?;
    (after..=end).find(|&q| {
        (0..3).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| q.checked_add(d))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        }) && off(q, 24).is_some_and(|p| objat(r, p))
    })
}

struct GroupCurveEnd {
    range: usize,
    next: usize,
}

const GROUP_CURVE_ZEROS: usize = 96;
/// The bytes before that curve's parameter range: i32 `-1` and u16 `0`.
const GROUP_CURVE_RANGE_LEAD: usize = 6;

fn group_curve_end(r: &Reader<'_>, at: usize) -> Option<GroupCurveEnd> {
    let mut tail = ref_curve_tail_end(r, at)?;
    if r.eq(tail, &[1, 0, 0, 0]) && off(tail, 4).is_some_and(|p| r.ffs(p, 4)) {
        // u32 `1` before the i32 `-1`.
        tail = tail.checked_add(4)?;
    }
    if !r.ffs(tail, 4) || !off(tail, 4).is_some_and(|p| r.zeros(p, 2)) {
        return None;
    }
    let range = tail.checked_add(GROUP_CURVE_RANGE_LEAD)?;
    let values = (0..4).all(|i| {
        8_usize
            .checked_mul(i)
            .and_then(|d| range.checked_add(d))
            .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
    });
    let after = range.checked_add(32)?;
    let end = after.checked_add(r.zero_run(after, GROUP_CURVE_ZEROS))?;
    // The low bytes of the tag or of the first coordinate can be zero, so that they start inside
    // the run.
    let next = (after..=end).rev().find_map(|at| {
        if objat(r, at) {
            return Some(at);
        }
        // Two end points and a small u32 count.
        let points = (0..6).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .is_some_and(|p| {
                    r.pf64(p)
                        .is_ok_and(|v| v == 0.0 || GROUP_CURVE_POINT_SIZES.contains(&v.abs()))
                })
        });
        let counted = off(at, 48).is_some_and(|p| {
            r.pu32(p)
                .is_ok_and(|n| (1..=GROUP_CURVE_POINT_COUNT_MAX).contains(&n))
        });
        // An object that opens where a coordinate would start ends the curve before it.
        let object = (0..6).any(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .is_some_and(|p| objat(r, p))
        });
        (points && counted && !object)
            .then(|| at.checked_add(52))
            .flatten()
    })?;
    values.then_some(GroupCurveEnd { range, next })
}

/// The size of a coordinate that is not zero. The bytes of a class tag give a smaller one.
const GROUP_CURVE_POINT_SIZES: std::ops::Range<f64> = 1.0e-30..1.0e3;
const GROUP_CURVE_POINT_COUNT_MAX: u32 = 16;

const GROUP_POINT_REACH: usize = 400;
/// The bytes from that block's first i32 `-12345` to the zero bytes before its point: three
/// i32 `-12345`, u32 `0` and the version.
const GROUP_POINT_AFTER_RUN: usize = 20;

/// The zero bytes after a curve reference's two i32 `-1`.
const CURVE_FLAG_TAIL_ZEROS: usize = 6;

const EDGE_TWO_HANDLE_REACH: usize = 160;
const EDGE_TWO_HANDLE_NAME_LEAD: usize = 48;

/// The zero bytes before the i32 `-1` that can stand in an in-context body's lead.
const IN_CONTEXT_BODY_FFS_AT: usize = 12;
/// The zero bytes after that `-1`, before the body's u32 `1`.
const IN_CONTEXT_BODY_FFS_TAIL: usize = 4;

/// Whether the `z` bytes at the reader are twelve zero bytes, i32 `-1` and four zero bytes.
fn in_context_body_ffs_lead(r: &Reader<'_>, z: usize) -> bool {
    z == IN_CONTEXT_BODY_FFS_AT + 4 + IN_CONTEXT_BODY_FFS_TAIL
        && r.zeros(r.p, IN_CONTEXT_BODY_FFS_AT)
        && off(r.p, IN_CONTEXT_BODY_FFS_AT).is_some_and(|p| r.ffs(p, 4))
        && off(r.p, IN_CONTEXT_BODY_FFS_AT + 4)
            .is_some_and(|p| r.zeros(p, IN_CONTEXT_BODY_FFS_TAIL))
}

const IN_CONTEXT_FACE_VALUES_REACH: usize = 256;

/// Whether an in-context face's box stands at `at`: four f64 (the first `ones` of magnitude 1),
/// u32 `1` and a compressed body, then u16 `0`, two u32, u16 `0` and the next object.
fn in_context_face_body_at(r: &Reader<'_>, at: usize, ones: usize) -> bool {
    let Some(body_at) = at.checked_add(32) else {
        return false;
    };
    // The body's end: its header (a zero byte, u32, zero byte), its length and the bytes.
    let body_end = body_at
        .checked_add(10)
        .and_then(|p| r.pu32(p).ok())
        .and_then(|b| usize::try_from(b).ok())
        .and_then(|b| body_at.checked_add(14)?.checked_add(b));
    (0..ones).all(|k| {
        8_usize
            .checked_mul(k)
            .and_then(|d| at.checked_add(d))
            .is_some_and(|p| r.pf64(p).is_ok_and(|v| v.abs() == 1.0))
    }) && r.eq(body_at, &[1, 0, 0, 0])
        && off(body_at, 4).is_some_and(|p| super::feature::isblob(r, p).unwrap_or(false))
        && body_end.is_some_and(|end| {
            r.zeros(end, 2)
                && off(end, 10).is_some_and(|p| r.zeros(p, 2))
                && off(end, 12).is_some_and(|p| objat(r, p))
        })
}

/// The zero bytes between an in-context cylinder's context component and its i32 `-1`.
const IN_CONTEXT_CYLINDER_LEAD: usize = 12;
/// The f64 of an in-context cylinder: the box (four f64) and the cylinder (seven f64).
const IN_CONTEXT_CYLINDER_VALUES: usize = 11;
/// The zero bytes between those values and the cylinder's u16 `3`.
const IN_CONTEXT_CYLINDER_TAIL: usize = 7;
/// The u16 `3` that ends an in-context cylinder.
const IN_CONTEXT_CYLINDER_END: [u8; 2] = [3, 0];

/// Where the values of an in-context cylinder start and where the cylinder ends, when its layout
/// stands at `at`, after its context component: twelve zero bytes, i32 `-1`, eleven f64, seven
/// zero bytes and u16 `3`.
fn in_context_cylinder_at(r: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    let values_at = at.checked_add(IN_CONTEXT_CYLINDER_LEAD + 4)?;
    let tail = values_at.checked_add(8 * IN_CONTEXT_CYLINDER_VALUES)?;
    let end_mark = tail.checked_add(IN_CONTEXT_CYLINDER_TAIL)?;
    let end = end_mark.checked_add(IN_CONTEXT_CYLINDER_END.len())?;
    (r.zeros(at, IN_CONTEXT_CYLINDER_LEAD)
        && off(at, IN_CONTEXT_CYLINDER_LEAD).is_some_and(|p| r.ffs(p, 4))
        && r.zeros(tail, IN_CONTEXT_CYLINDER_TAIL)
        && r.eq(end_mark, &IN_CONTEXT_CYLINDER_END))
    .then_some((values_at, end))
}

/// The most zero bytes between an in-context body's context component and its u32 `1`.
const IN_CONTEXT_BODY_LEAD: usize = 32;
const IN_CONTEXT_TAIL_REACH: usize = 64;

const ENTITY_NAME_LEAD: usize = 6;

/// Whether six zero bytes and the next object, with no name, stand where an entity's name can.
fn zeros_before_object_at(r: &Reader<'_>) -> bool {
    r.zeros(r.p, ENTITY_NAME_LEAD)
        && off(r.p, ENTITY_NAME_LEAD).is_some_and(|p| objat(r, p))
        && off(r.p, 2).is_some_and(|p| !objat(r, p))
}

fn entname(r: &mut Reader<'_>) -> Res<V> {
    if let Some(name) = r
        .string_after_zeros(r.p, ENTITY_NAME_LONG_LEAD)
        .filter(|&name| {
            sub(name, r.p)
                .is_some_and(|d| [2, ENTITY_NAME_LEAD, ENTITY_NAME_LONG_LEAD].contains(&d))
        })
    {
        r.p = name;
        return Ok(V::Str(r.cstring()?));
    }
    if zeros_before_object_at(r) {
        // Six zero bytes and no name before the next object.
        r.skip(ENTITY_NAME_LEAD);
        return Ok(V::None);
    }
    if r.eq(r.p, &[0, 0])
        && off(r.p, 2).is_some_and(|p| isclass(r, p, &["moSkIntersectInfo_c"]).unwrap_or(false))
    {
        r.skip(2);
        let info = r.ptr(None)?;
        if let Some(name) = info
            .value()
            .map(|v| v.get("name"))
            .filter(|n| n.as_str().is_some())
        {
            return Ok(name.clone());
        }
    }
    Ok(V::None)
}

pub(crate) fn skintersect(r: &mut Reader<'_>) -> Res<V> {
    let b = r.slice(r.p, 20).to_vec();
    r.skip(20);
    let name = if r.eq(r.p, &STRING_MARKER) {
        V::Str(r.cstring()?)
    } else {
        V::None
    };
    Ok(V::map([("record", V::Bytes(b)), ("name", name)]))
}

const MATE_REFERENCE_REACH: usize = 128;

const HANDLE_VERSION_MIN: u32 = 3000;

/// The zero bytes of a handle block's zero version and the twelve zero bytes after it.
const HANDLE_ZERO_VERSION_TAIL: usize = 16;

/// Whether a sketch-entity handle block's version slot at `at` holds a
/// version number: a `SolidWorks` version, or a number from
/// `HANDLE_VERSION_MIN` up to 9000.
fn handle_version(r: &Reader<'_>, at: usize) -> bool {
    isver(r, at)
        || r.pu32(at)
            .is_ok_and(|v| (HANDLE_VERSION_MIN..9000).contains(&v))
}

/// Whether a curve's parameter range stands at `at`: two finite increasing
/// f64, then byte `0` and two i32 `-1`, or byte `1` and a compressed body.
fn curve_range_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(end_at) = at.checked_add(8) else {
        return false;
    };
    let (Ok(start), Ok(end)) = (r.pf64(at), r.pf64(end_at)) else {
        return false;
    };
    let Some(flag_at) = at.checked_add(16) else {
        return false;
    };
    let Some(tail_at) = at.checked_add(17) else {
        return false;
    };
    start.is_finite()
        && end.is_finite()
        && start < end
        && ((r.eq(flag_at, &[0]) && r.ffs(tail_at, 8))
            || (r.eq(flag_at, &[1]) && super::feature::isblob(r, tail_at).unwrap_or(false)))
}

pub(crate) fn cseh_tail(r: &mut Reader<'_>, nok: bool) -> Res<V> {
    if !nok {
        r.u32()?;
    }
    if r.st.mate && selection_head(r, r.p) {
        return Ok(V::None);
    }
    if r.u16()? > 1 {
        return Err(bad("cseh u16 0"));
    }
    let c2 = r.ptr(None)?;
    if c2.is_obj() {
        if r.zeros(r.p, 14) && tagword(r.pu16(at_off(r.p, 14, "cseh tag")?)?) {
            r.skip(14);
        } else if r.eq(r.p, &[0, 0]) && off(r.p, 2).is_some_and(|p| objat(r, p)) {
            // A context component of form C ends with the zero bytes and i32
            // -1 itself: u16 0 follows it.
            r.skip(2);
        } else if let Some(at) = r
            .string_after_zeros(r.p, CSEH_NAME_REACH)
            .filter(|&at| at > r.p)
            .or_else(|| versioned_name_at(r, r.p))
        {
            r.p = at;
            return Ok(V::List(vec![V::from(c2), V::Str(r.cstring()?)]));
        } else if r.zeros(r.p, 12) && off(r.p, 12).is_some_and(|p| r.eq(p, &[1, 0, 0, 0, 0, 0])) {
            // Twelve zero bytes, u32 `1` and u16 `0` after the context component's transforms.
            r.skip(18);
            let mut n = V::map([("context", V::from(c2))]);
            cseh_backed(r, &mut n)?;
            return Ok(n);
        } else if super::feature::component_transform::component_transforms_at(r, r.p) {
            let mut n = cseh_transforms(r)?;
            n.set("context", V::from(c2));
            return Ok(n);
        } else if r.eq(r.p, &zeros12_then(&[0xff; 4]))
            && (0..3).all(|i| {
                r.p.checked_add(CSEH_POINT_LEAD)
                    .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                    .is_some_and(|p| {
                        r.pf64(p).is_ok_and(|v| {
                            v == 0.0 || (CSEH_POINT_MIN..FACE_FORM_BOX_LIMIT).contains(&v.abs())
                        })
                    })
            })
            && off(r.p, CSEH_POINT_LEAD + 24).is_some_and(|p| objat(r, p))
        {
            // Twelve zero bytes, i32 `-1` and a point (three f64) before the next object.
            r.skip(CSEH_POINT_LEAD);
            let point = f64s(r, 3)?;
            return Ok(V::map([("context", V::from(c2)), ("point", point)]));
        } else {
            let mut x = zeros12_then(&[0xff; 4]);
            x.extend_from_slice(&[0, 0]);
            r.expect_bytes(&x, "cseh context tail")?;
        }
    } else {
        // `blk = r.b[r.p:r.p+58]`: its offsets below are `p + i`.
        let p = r.p;
        let two = off(p, 20).is_some_and(|q| r.eq(q, &M12345[..8]))
            && off(p, 28).is_some_and(|q| r.zeros(q, 4));
        // The version u32 of the block: zero, or a handle block version.
        let version_word = off(p, 32).is_some_and(|q| r.zeros(q, 4) || handle_version(r, q));
        let named = if two
            && version_word
            && off(p, 36).is_some_and(|q| r.zeros(q, 18))
            && off(p, 54).is_some_and(|q| r.eq(q, &STRING_MARKER))
        {
            Some(54)
        } else {
            named_words_block(r, p).then(|| named_block_len(r))
        };
        if let Some(len) = named {
            r.skip(len);
            return Ok(V::List(vec![V::None, V::Str(r.cstring()?)]));
        }
        if two
            && off(p, 32).is_some_and(|q| handle_version(r, q))
            && off(p, 36).is_some_and(|q| r.zeros(q, 8))
            && off(p, 44).is_some_and(|q| curve_range_at(r, q))
        {
            // Eight zero bytes and the curve's parameter range after the
            // version.
            r.skip(44);
            let range = f64s(r, 2)?;
            return Ok(V::List(vec![V::None, range]));
        }
        if two
            && off(p, 32).is_some_and(|q| handle_version(r, q))
            && off(p, 36).is_some_and(|q| r.zeros(q, 8))
            && r.st.sk.mirror()
            && off(p, 44).is_some_and(|q| super::feature::ref_plane::plane_geom_point_at(r, q))
        {
            // Eight zero bytes after the version, then a plane geometry's point form.
            r.skip(44);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if two
            && off(p, 32).is_some_and(|q| handle_version(r, q) || r.zeros(q, 4))
            && off(p, 36).is_some_and(|q| r.zeros(q, 20))
        {
            r.skip(56);
            if r.eq(r.p, &[0, 0, 0xff, 0xfe, 0xff]) {
                r.skip(2);
                return Ok(V::List(vec![V::None, V::Str(r.cstring()?)]));
            }
            return Ok(V::List(vec![V::None, V::None]));
        } else if two
            && version_word
            && off(p, 36).is_some_and(|q| r.zeros(q, 16))
            && off(p, 52).is_some_and(|q| !r.zeros(q, 4))
        {
            r.skip(52);
            return Ok(V::List(vec![V::None, entname(r)?]));
        } else if two
            && off(p, 32).is_some_and(|q| handle_version(r, q))
            && off(p, 36).is_some_and(|q| r.zeros(q, 12))
            && off(p, 48).is_some_and(|q| !r.zeros(q, 4))
        {
            r.skip(48);
            return Ok(V::List(vec![V::None, entname(r)?]));
        }
        if two
            && off(p, 32).is_some_and(|q| r.zeros(q, HANDLE_ZERO_VERSION_TAIL))
            && off(p, 32 + HANDLE_ZERO_VERSION_TAIL).is_some_and(|q| !r.zeros(q, 4))
        {
            // A version of `0` and twelve zero bytes.
            r.skip(32 + HANDLE_ZERO_VERSION_TAIL);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if two
            && off(p, 32).is_some_and(|q| handle_version(r, q))
            && off(p, 36).is_some_and(|q| r.zeros(q, 8))
            && off(p, 44).is_some_and(|q| !r.zeros(q, 4))
        {
            // Eight zero bytes after the version.
            r.skip(44);
            return Ok(V::List(vec![V::None, entname(r)?]));
        }
        if let Some(start) = isver(r, p)
            .then(|| {
                p.checked_add(4)
                    .and_then(|q| handle_transforms_after_zeros(r, q))
            })
            .flatten()
        {
            // The version and a long zero run before the component transforms.
            r.p = start;
            return cseh_transforms(r);
        }
        if !off(p, 20).is_some_and(|q| r.eq(q, &M12345))
            && (!off(p, 32).is_some_and(|q| r.zeros(q, 4))
                || !off(p, 36).is_some_and(|q| isver(r, q)))
            && super::feature::component_transform::component_transforms_at(r, p)
        {
            return cseh_transforms(r);
        }
        if !off(p, 20).is_some_and(|q| r.eq(q, &M12345))
            && (!off(p, 32).is_some_and(|q| r.zeros(q, 4))
                || !off(p, 36).is_some_and(|q| isver(r, q)))
        {
            return Err(bad(format!("cseh -12345 run at {p}")));
        }
        let q = at_off(r.p, 40, "cseh q")?;
        let q_16 = at_off(q, 16, "cseh q_16")?;
        let q_12 = at_off(q, 12, "cseh q_12")?;
        if let Some(at) = [q_16, q_12].into_iter().find(|&at| {
            r.zeros(q, 12)
                && (at == q_12 || r.ffs(q_12, 4))
                && (curve_range_at(r, at) || arc_range_before_circle_at(r, at))
        }) {
            // Twelve zero bytes, an optional i32 `-1` and the curve's parameter range after the
            // version.
            r.p = at;
            let range = f64s(r, 2)?;
            return Ok(V::List(vec![V::None, range]));
        }
        let w = r.pu16(at_off(q, 14, "cseh w")?)?;
        let point_end = at_off(q_16, POINT_BYTES, "cseh point end")?;
        let backed = r.zeros(q_16, 2) && off(q, 18).is_some_and(|at| backed_geometry_at(r, at));
        let point_tail = if !r.zeros(q, 12) || !r.ffs(q_12, 4) || backed {
            None
        } else if r.eq(point_end, &[1, 0, 0])
            && off(point_end, 3).is_some_and(|at| {
                objat(r, at) || r.zeros(at, 8) || super::feature::flag_run_end(r, at).is_some()
            })
        {
            Some(3)
        } else if (objat(r, point_end) && !r.eq(point_end, &[0, 0]) && !r.st.sk.pattern_direction())
            || (r.st.sk.mirror()
                && r.pf64(point_end)
                    .is_ok_and(|v| v.is_finite() && v.abs() < FACE_FORM_BOX_LIMIT)
                && off(point_end, 16).is_some_and(|at| r.zeros(at, 24)))
        {
            Some(0)
        } else if r.pf64(point_end).is_ok_and(|v| v == 1.0)
            && off(point_end, 8).is_some_and(|at| r.zeros(at, 4))
            && off(point_end, 12).is_some_and(|at| objat(r, at))
        {
            Some(12)
        } else if r.zeros(point_end, 4) && off(point_end, 4).is_some_and(|at| objat(r, at)) {
            Some(4)
        } else if (r.open.iter().any(|(c, _)| &**c == "moTablePattern_c")
            && r.eq(point_end, &[1, 0, 0, 0])
            && off(point_end, 6).is_some_and(|at| isclass(r, at, &["suObArray"]).unwrap_or(false))
            && (0..3).all(|i| {
                8_usize
                    .checked_mul(i)
                    .and_then(|d| q_16.checked_add(d))
                    .is_some_and(|at| r.pf64(at).is_ok_and(f64::is_finite))
            }))
            || (!(r.st.end_target && r.zeros(q_16, 8)) && framed_values_after_point(r, q_16))
        {
            Some(0)
        } else {
            r.len()
                .checked_sub(point_end)
                .filter(|&rest| rest <= POINT_STREAM_END_ZEROS && r.zeros(point_end, rest))
        };
        if let Some(tail) = point_tail {
            // A point handle: the point after the i32 `-1`, then u16 `1` and a
            // byte, f64 `1` and u32 `0`, u32 `0`, or nothing before the next object; or zero
            // bytes up to the stream's end.
            r.p = q_16;
            let point = f64s(r, 3)?;
            r.skip(tail);
            return Ok(V::List(vec![V::None, point]));
        }
        if r.zeros(q, 12)
            && !r.ffs(q_12, 4)
            && off(q_12, POINT_BYTES).is_some_and(|at| objat(r, at))
            && r.pf64(q_12).is_ok_and(f64::is_finite)
        {
            // A point handle with no i32 `-1`: twelve zero bytes after the
            // version, then the point before the next object.
            r.p = q_12;
            let point = f64s(r, 3)?;
            return Ok(V::List(vec![V::None, point]));
        }
        if r.st.sk.mirror()
            && r.zeros(q, 12)
            && super::feature::ref_plane::plane_geom_point_at(r, q_12)
        {
            // Twelve zero bytes after the version, then a plane geometry's point form.
            r.p = q_12;
            return Ok(V::List(vec![V::None, V::None]));
        }
        if r.st.reference.plane_tail
            && r.zeros(q, 12)
            && !r.ffs(q_12, 4)
            && !tagword(w)
            && r.pf64(q_12)
                .is_ok_and(|v| v.is_finite() && v != 0.0 && v.abs() < FACE_FORM_BOX_LIMIT)
        {
            // The face form: twelve zero bytes after the version, then the box.
            r.skip(52);
            return Ok(V::List(vec![V::None, V::None]));
        } else if two
            && off(p, 32).is_some_and(|at| isver(r, at))
            && off(p, 36).is_some_and(|at| r.zeros(at, 12))
            && off(p, 48).is_some_and(|at| !r.zeros(at, 4))
        {
            r.skip(48);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if r.zeros(q, 14) && (tagword(w) || (w == 0 && !r.zeros(q_16, 2))) {
            // Fourteen zero bytes after the version, then the pointer (a null one when the
            // owner's words follow it).
            r.skip(54);
        } else {
            r.skip(58);
        }
    }
    let p = r.ptr(None)?;
    let nm = entname(r)?;
    Ok(V::List(vec![V::from(p), nm]))
}

const SETTINGS_WORD_PAIRS: usize = 16;
const SETTINGS_WORD_LEADS: [usize; 2] = [8, 16];
const SETTINGS_WORD_TRAILS: [usize; 2] = [12, 4];

const ENTITY_NAME_LONG_LEAD: usize = 12;

/// The zero bytes between the i32 `-1` and the name of a handle whose context component a version
/// follows.
const VERSIONED_NAME_ZEROS: usize = 10;

/// Where the name `CString` of a handle stands whose context component ends at `at`: after a handle
/// block version, twelve zero bytes, i32 `-1` and ten zero bytes.
fn versioned_name_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    // The rule of the component can take the version, which the component writes in other files.
    [Some(at), at.checked_sub(4)]
        .into_iter()
        .flatten()
        .find_map(|at| {
            let tail = zeros12_then(&[0xff; 4]);
            let tail_at = at.checked_add(4)?;
            let zeros = tail_at.checked_add(tail.len())?;
            let name = zeros.checked_add(VERSIONED_NAME_ZEROS)?;
            (handle_version(r, at)
                && r.eq(tail_at, &tail)
                && r.zeros(zeros, VERSIONED_NAME_ZEROS)
                && r.eq(name, &STRING_MARKER))
            .then_some(name)
        })
}

const CSEH_NAME_REACH: usize = 32;
/// The twelve zero bytes and i32 `-1` before the point of a context component's tail.
const CSEH_POINT_LEAD: usize = 16;
const CSEH_POINT_MIN: f64 = 1.0e-30;

const BEND_ITEMS_MAX: usize = 256;
const BEND_HEAD_WORD: u32 = 16;

const BEND_TAIL_ZEROS: usize = 23;
const BEND_REF_TYPE_MAX: u16 = 5;
/// The words a bend item reference can write between its type and its object: u16 `0`, u32 `1` and
/// u32 `0`.
const BEND_REF_WORDS: [u8; 10] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

/// The bytes a bend item reference without an object writes after its type: three i32 `-2` and
/// u32 `0`.
const BEND_NULL_REF: [u8; 16] = [
    0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0, 0, 0, 0,
];

/// Whether a bend item reference stands at `q`: a u16 type from `1` to [`BEND_REF_TYPE_MAX`], a u16,
/// optionally [`BEND_REF_WORDS`], and its object; or the type and [`BEND_NULL_REF`].
fn bend_ref_at(r: &Reader<'_>, q: usize) -> bool {
    r.pu16(q)
        .is_ok_and(|t| (1..=BEND_REF_TYPE_MAX).contains(&t))
        && (off(q, 4).is_some_and(|p| {
            objat(r, p)
                || bend_ref_words(r, p)
                    .and_then(|len| p.checked_add(len))
                    .is_some_and(|end| objat(r, end))
        }) || off(q, 2).is_some_and(|p| r.eq(p, &BEND_NULL_REF)))
}

/// The bytes between a bend item reference's u16 and its object: [`BEND_REF_WORDS`], or u16 `0`, a
/// small u32 and u32 `0` or `1`.
fn bend_ref_words(r: &Reader<'_>, at: usize) -> Option<usize> {
    (r.eq(at, &BEND_REF_WORDS)
        || (r.zeros(at, 2)
            && off(at, 2)
                .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= u32::from(BEND_REF_TYPE_MAX)))
            && off(at, 6).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= 1))))
    .then_some(BEND_REF_WORDS.len())
}

const BEND_REF_CLASSES: [&str; 3] = ["moLoopRef_c", "moEdgeRef_c", "moFaceRef_c"];

const BEND_ITEM_WORD_MAX: u32 = 64;

/// Whether a bend item starts at `q`: u32 `0`, u32 `1`, a small u32 and i32 `-2`.
fn bend_item_at(r: &Reader<'_>, q: usize) -> bool {
    r.eq(q, &[0, 0, 0, 0, 1, 0, 0, 0])
        && off(q, 8).is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= BEND_ITEM_WORD_MAX))
        && off(q, 12).is_some_and(|p| r.eq(p, &[0xfe, 0xff, 0xff, 0xff]))
}

/// The block that ends a bend item: three i32 `-2`, two u32 `0` and three i32 `-2`.
fn bend_item_block() -> Vec<u8> {
    [-2_i32, -2, -2, 0, 0, -2, -2, -2]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect()
}

/// The bend lines after a sheet-metal sketch's bend references: the line handles, an optional u16
/// `0`, a little-endian u32, u32 `16`, u32 `1`, a u32 count of handles and that many i32 `-1`, then the bend items. An
/// item writes u32 `0`, u32 `1`, a u32, i32 `-2` and its index, then references (each a u16 type, a
/// u16, optionally u16 `0`, u32 `1` and u32 `0`, and a `moLoopRef_c`, `moEdgeRef_c` or `moFaceRef_c`,
/// or a type, three i32 `-2` and u32 `0`; u16 `0` can stand between two references, and a reference
/// after the first can be its object alone), optionally two u32 `0`, the last reference's
/// version and u32 `0`, then u32 `0` (or u16 `0`), the item block, u32 `0` and u16 `0`.
fn bend_lines(r: &mut Reader<'_>) -> Res<V> {
    let mut lines = Vec::new();
    while ishandle(r)? {
        lines.push(V::from(r.ptr(None)?));
    }
    if r.zeros(r.p, 2)
        && off(r.p, 6).is_some_and(|p| r.pu32(p).is_ok_and(|w| w == BEND_HEAD_WORD))
        && off(r.p, 10).is_some_and(|p| r.pu32(p).is_ok_and(|w| w == 1))
    {
        // u16 `0` before the head.
        r.skip(2);
    }
    let head = r.u32()?;
    if r.u32()? != BEND_HEAD_WORD || r.u32()? != 1 {
        return Err(bad(format!("bend block head at +{}", r.p)));
    }
    let k = r.u32()?;
    if usize::try_from(k).ok() != Some(lines.len()) {
        return Err(bad(format!("bend line count at +{}", r.p)));
    }
    for _ in 0..k {
        // i32 `-1` or `-2`.
        if r.eq(r.p, &[0xfe, 0xff, 0xff, 0xff]) {
            r.skip(4);
        } else {
            r.expect_bytes(&[0xff; 4], "bend line -1")?;
        }
    }
    let mut items = Vec::new();
    while bend_item_at(r, r.p) && items.len() < BEND_ITEMS_MAX {
        r.skip(16);
        let index = r.u32()?;
        let mut refs = Vec::new();
        loop {
            if r.zeros(r.p, 2) && off(r.p, 2).is_some_and(|p| bend_ref_at(r, p)) {
                r.skip(2);
            }
            if !refs.is_empty() && isclass(r, r.p, &BEND_REF_CLASSES)? {
                // A further reference object with no type or word before it.
                let object = r.ptr(Some(&BEND_REF_CLASSES))?;
                refs.push(V::map([("ref", V::from(object))]));
                continue;
            }
            if !bend_ref_at(r, r.p) {
                break;
            }
            let kind = r.u16()?;
            if r.eq(r.p, &BEND_NULL_REF) {
                r.skip(BEND_NULL_REF.len());
                refs.push(V::map([("type", V::from(kind))]));
                continue;
            }
            let word = r.u16()?;
            if !objat(r, r.p) {
                r.skip(bend_ref_words(r, r.p).unwrap_or(BEND_REF_WORDS.len()));
            }
            let object = r.ptr(Some(&BEND_REF_CLASSES))?;
            refs.push(V::map([
                ("type", V::from(kind)),
                ("word", V::from(word)),
                ("ref", V::from(object)),
            ]));
        }
        let mut version = V::None;
        if r.zeros(r.p, 8)
            && off(r.p, 8).is_some_and(|p| isver(r, p))
            && off(r.p, 12).is_some_and(|p| r.zeros(p, 4))
        {
            // The last reference's version after two u32 `0`, and u32 `0`.
            r.skip(8);
            version = V::from(r.u32()?);
            r.skip(4);
        }
        if r.zeros(r.p, 2) && off(r.p, 2).is_some_and(|p| r.eq(p, &bend_item_block())) {
            // u16 `0` in place of the u32 `0`.
            r.skip(2);
        } else {
            r.expect_zeros(4, "bend item u32 0")?;
        }
        r.expect_bytes(&bend_item_block(), &format!("bend item block at +{}", r.p))?;
        r.expect_zeros(6, "bend item end")?;
        items.push(V::map([
            ("index", V::from(index)),
            ("refs", V::List(refs)),
            ("version", version),
        ]));
    }
    r.expect_bytes(&[1], "bend frame u8 1")?;
    let frame = V::List(frame(r, "bend frame")?);
    r.expect_zeros(3, "bend frame zero bytes")?;
    let flag = r.u8()?;
    if flag > 1 {
        return Err(bad("bend frame end flag"));
    }
    r.expect_zeros(BEND_TAIL_ZEROS, "bend tail zero bytes")?;
    Ok(V::map([
        ("lines", V::List(lines)),
        ("head", V::from(head)),
        ("items", V::List(items)),
        ("frame", frame),
        ("flag", V::from(flag)),
    ]))
}

const SKETCH_FACE_WORD_COUNT_MAX: usize = 8;
const SKETCH_FACE_WORD_MAX: u32 = 16;
/// The bytes before a sketch's face words after bend lines when two u16 flags stand there: four
/// zero bytes and the flags.
const FLAGGED_FACE_LEAD: usize = 8;

/// Whether a sketch's face words after bend lines start at `at` with four zero bytes and two u16
/// flags, not both `0`: the flags, four small u32 and the face reference.
fn flagged_face_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 4)
        && off(at, 4).is_some_and(|p| !r.zeros(p, 4) && r.pu16(p).is_ok_and(|w| w <= 1))
        && off(at, 6).is_some_and(|p| r.pu16(p).is_ok_and(|w| w <= 1))
        && (0..4).all(|i| {
            at.checked_add(FLAGGED_FACE_LEAD)
                .and_then(|p| 4_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX))
        })
        && off(at, FLAGGED_FACE_LEAD + 16).is_some_and(|p| objat(r, p))
}
const PROFILE_DATA_REACH: usize = 48;
/// The most non-zero bytes (one u32 or f64) before a sketch's profile data.
const PROFILE_DATA_VALUE_BYTES: usize = 8;

/// The bytes from a component profile's version to the point of its
/// handle form: twelve zero bytes, i32 `-1`, a u32 and u16 `0`.
const COMP_PROFILE_HANDLE_POINT: usize = 22;
const COMP_PROFILE_POINT_LEAD: usize = 8;
/// The zero bytes between that point and its two u32.
const COMP_PROFILE_POINT_GAP: usize = 8;

const MESH_VERTEX_HANDLE_REACH: usize = 160;
const MESH_VERTEX_ZEROS: usize = 32;
const MESH_VERTEX_NAME_REACH: usize = 32;

/// `moCompMeshFeatureFacetVertex_c`: a `moUnitComponent_c`, words up to a
/// handle run of three i32 `-12345`, u32 `0`, the version, zero bytes, the
/// backed-up point (`moPointBackedUpData_c`), zero bytes and the entity's
/// name.
pub(crate) fn meshvertex(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let reach = at_off(r.p, MESH_VERTEX_HANDLE_REACH, "mesh vertex reach")?;
    let Some(run) = r.find(&M12345, r.p, reach) else {
        return Err(bad(format!("mesh vertex handle at +{}", r.p)));
    };
    let word_len = sub_at(run, r.p, "mesh vertex words")?;
    let words = r.slice(r.p, word_len).to_vec();
    r.p = at_off(run, 12, "mesh vertex version")?;
    r.expect_zeros(4, "mesh vertex u32 0")?;
    let version = r.u32()?;
    let Some(point) = object_after_zeros(r, r.p, MESH_VERTEX_ZEROS) else {
        return Err(bad(format!("mesh vertex point at +{}", r.p)));
    };
    r.p = point;
    let point = r.ptr(Some(&["moPointBackedUpData_c"]))?;
    let Some(name) = r.string_after_zeros(r.p, MESH_VERTEX_NAME_REACH) else {
        return Err(bad(format!("mesh vertex name at +{}", r.p)));
    };
    r.p = name;
    let name = r.cstring()?;
    Ok(V::map([
        ("words", V::Bytes(words)),
        ("version", V::from(version)),
        ("point", V::from(point)),
        ("name", V::Str(name)),
    ]))
}

/// The bytes of a point: three f64.
const POINT_BYTES: usize = 24;

const FACE_FORM_BOX_LIMIT: f64 = 1.0e3;

pub(crate) fn compskent(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let id = r.u32()?;
    let stamp = r.u32()?;
    let handle = r.ptr(None)?;
    let slot = handle.value().and_then(V::as_int);
    let slot = slot.and_then(|slot| u16::try_from(slot).ok());
    match (handle.class(), slot) {
        (Some("sgPointHandle"), slot) => r.note_sketch_point(id, slot),
        (Some(class), Some(slot)) => {
            r.note_sketch_curve(id, class, slot);
            if class == "sgLineHandle" {
                r.note_sketch_line(id, slot);
            }
        }
        _ => {}
    }
    if r.st.sk.handle_units() {
        // An entry of a dimension handle's entity list ends with a u32.
        let word = r.u32()?;
        return Ok(V::List(vec![
            V::from(id),
            V::from(stamp),
            V::from(handle),
            V::from(word),
        ]));
    }
    if in_spatial_dim_handle(r) {
        // An operand of a spatial dimension handle ends after one u32.
        return Ok(V::from(r.u32()?));
    }
    cseh_tail(r, false)
}

const SILHOUETTE_NAME_LEAD: usize = 16;
/// The most zero bytes before a silhouette edge's handle block.
const SILHOUETTE_ZEROS: usize = 200;
/// The zero bytes between a silhouette edge's handle block and its name.
const SILHOUETTE_NAME_ZEROS: usize = 10;

/// `moSplineControlPolygonControl_c`: the spline point it controls (a reference and a u16),
/// i32 `-1` and u32 `0`.
pub(crate) fn splinepolygon(r: &mut Reader<'_>) -> Res<V> {
    let point = super::feature::short_or_long_ref(r)?;
    let slot = r.u16()?;
    r.expect_bytes(&[0xff; 4], "spline polygon -1")?;
    r.expect_zeros(4, "spline polygon u32 0")?;
    Ok(V::map([("point", V::from(point)), ("slot", V::from(slot))]))
}

fn spline_control(
    r: &mut Reader<'_>,
    values: usize,
    head: &'static str,
    index_head: &'static str,
) -> Res<V> {
    let point = super::feature::short_or_long_ref(r)?;
    let slot = r.u16()?;
    r.expect_bytes(&[0xff; 4], head)?;
    r.u32()?;
    let index = r.u16()?;
    r.expect_bytes(&[0xff; 4], index_head)?;
    r.u32()?;
    let values = f64s(r, values)?;
    Ok(V::map([
        ("point", V::from(point)),
        ("slot", V::from(slot)),
        ("index", V::from(index)),
        ("values", values),
    ]))
}

/// `moSplineTangencyControl_c`: the spline point it controls (a reference,
/// u16, i32 `-1` and u32 `0`), a u16 index, i32 `-1`, u32 `0` and six f64.
pub(crate) fn splinetangency(r: &mut Reader<'_>) -> Res<V> {
    spline_control(r, 6, "tangency control -1", "tangency control index -1")
}

const SPLINE_CURVATURE_VALUES: usize = 10;

/// `moSplineCurvatureControl_c`: the spline point it controls and an index, as a tangency
/// control writes them, then ten f64.
pub(crate) fn splinecurvature(r: &mut Reader<'_>) -> Res<V> {
    spline_control(
        r,
        SPLINE_CURVATURE_VALUES,
        "curvature control -1",
        "curvature control index -1",
    )
}

/// `mo3DPlaneBackedUpData_c`: the plane's origin, normal and x direction
/// as nine f64.
pub(crate) fn planebackup(r: &mut Reader<'_>) -> Res<V> {
    let frame = f64s(r, 9)?;
    r.st.sk.set_plane_3d(true);
    Ok(frame)
}

pub(crate) fn pointbackup(r: &mut Reader<'_>) -> Res<V> {
    f64s(r, 3)
}

pub(crate) fn enthandle(r: &mut Reader<'_>) -> Res<V> {
    let slot = r.u16()?;
    r.u32()?;
    r.u32()?;
    if handle_word(r) {
        r.expect_bytes(&[0, 0], "ent handle u16 0")?;
    }
    Ok(V::from(slot))
}

const DIM_LAST_SHORT_TAIL: usize = 16;
const DIM_HANDLE_TAIL: usize = 14;

/// The zero bytes before a spline's compressed body.
const SPLINE_BODY_LEAD: usize = 6;

/// The lengths of a dimension's tail before the next dimension; the shortest is an arc length
/// dimension's third handle and u16 `1`.
const DIM_TAIL_LENGTHS: [usize; 5] = [30, 32, 34, 36, 14];

const DIM_COUNT_LEAD_ZEROS: usize = 10;

const HANDLE_BODY: usize = 10;
const HANDLE_BODY_BEFORE_7000: usize = 6;
const PLACEHOLDER_HANDLE_BODY: usize = 14;
const ENT_HANDLE_BODY: usize = 12;
/// The bytes of an `sgEntHandle` object after its class below [`HANDLE_WORD_VERSION`], which writes no u16 `0` after
/// its u32 values.
const ENT_HANDLE_BODY_BEFORE_7000: usize = crate::layout::ent_handle_body_before_7000::LEN;
/// The bytes of an `sgSlotHandle` cell after its handle's body and selector: a u16 point index,
/// i32 `-1` and u32 `0`.
const SLOT_HANDLE_CELL: usize = 10;

fn handle_body_length(
    r: &Reader<'_>,
    at: usize,
    class: &str,
    classes: &[(u32, String)],
) -> Option<(usize, bool)> {
    if !class.ends_with("Handle") {
        return None;
    }
    if class == "sgEntHandle" {
        let body = if handle_word(r) {
            ENT_HANDLE_BODY
        } else {
            ENT_HANDLE_BODY_BEFORE_7000
        };
        return Some((body, false));
    }
    let body = if handle_word(r) {
        let slot = r.pu16(at).ok()?;
        let first = r.pu32(at.checked_add(2)?).ok()?;
        let placeholder = slot == HANDLE_PLACEHOLDER
            && first != 0xffff_ffff
            && first != 0xffff_fffe
            && r.pu32(at.checked_add(6)?).ok()? == 0xffff_ffff
            && off(at, HANDLE_BODY).is_some_and(|p| r.zeros(p, 4));
        if placeholder {
            PLACEHOLDER_HANDLE_BODY
        } else {
            HANDLE_BODY
        }
    } else {
        HANDLE_BODY_BEFORE_7000
    };
    if class != "sgSlotHandle" {
        return Some((body, false));
    }
    let selector = at.checked_add(body)?;
    let nested = r
        .class_tag_at(selector)
        .and_then(|index| {
            classes
                .iter()
                .find(|(declared, _)| *declared == index)
                .map(|(_, class)| class.as_str())
                .or_else(|| r.known.get(&index).map(|class| &**class))
        })
        .is_some_and(|class| class == "sgSlotHandle");
    let end = r.tag_end(selector).checked_add(SLOT_HANDLE_CELL)?;
    Some((end.checked_sub(at)?, nested))
}

/// The values of each u16 that opens the tail of a dimension before swVersion 8000.
const SHORT_TAIL_WORDS: std::ops::RangeInclusive<u16> = 1..=3;

/// Whether the tail of a dimension before swVersion 8000 stands at `at`.
fn short_tail_at(r: &Reader<'_>, at: usize) -> bool {
    (0..3).all(|i| {
        at.checked_add(dim_tail_8000::WORDS)
            .and_then(|p| 2_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
            .is_some_and(|p| r.pu16(p).is_ok_and(|word| SHORT_TAIL_WORDS.contains(&word)))
    }) && off(at, dim_tail_8000::ZERO).is_some_and(|p| {
        r.pu32(p)
            .is_ok_and(|word| word == dim_tail_8000::ZERO_VALUE)
    })
}

/// The count of handle objects from the reader's position and the offset of the tail that
/// follows them in a dimension before swVersion 8000, where that tail follows them. The run
/// counts map indices as the reader does: a declaration takes two, a class tag one, and a
/// back-reference none.
fn handles_before_short_tail(r: &Reader<'_>) -> Option<(usize, usize)> {
    let mut at = r.p;
    let mut counter = r.counter;
    let mut classes: Vec<(u32, String)> = Vec::new();
    let mut objects: Vec<(u32, String)> = Vec::new();
    let named = |list: &[(u32, String)], map: &ClassTable, index: u32| {
        list.iter()
            .find(|(at, _)| *at == index)
            .map(|(_, class)| class.clone())
            .or_else(|| map.get(&index).map(ToString::to_string))
    };
    let mut handles = 0_usize;
    while !short_tail_at(r, at) {
        let body = r.body_at(at).ok()?;
        let (class, opens) = if r.eq(at, &[0xff; 2]) {
            let class = class_name_at(r, at).ok()??;
            classes.push((counter, class.clone()));
            counter = counter.checked_add(1)?;
            (class, true)
        } else if let Some(index) = r.class_tag_at(at) {
            (named(&classes, &r.known, index)?, true)
        } else {
            (named(&objects, &r.objs, r.back_ref_at(at)?)?, false)
        };
        at = body;
        if opens {
            objects.push((counter, class.clone()));
            counter = counter.checked_add(1)?;
            let (length, nested) = handle_body_length(r, body, &class, &classes)?;
            at = at.checked_add(length)?;
            if nested {
                objects.push((counter, "sgSlotHandle".to_owned()));
                counter = counter.checked_add(1)?;
            }
        } else if !class.ends_with("Handle") {
            return None;
        }
        handles = handles.checked_add(1)?;
    }
    Some((handles, at))
}

pub(crate) fn pntpntdist(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class();
    r.expect_zeros(4, "dim u32 0")?;
    let p = if r.back_ref_at(r.p).is_some() {
        let parameter = r.ptr(None)?;
        r.expect_zeros(2, "dim parameter reference u16 0")?;
        let trailer = super::feature::parameter_trailer(r)?;
        for _ in 0..trailer.operands {
            r.ptr(None)?;
        }
        parameter
    } else {
        r.obj(None)?
    };
    if !handle_word(r)
        && class.as_deref() == Some("sgCircleDim")
        && (isdim(r, r.p)? || (r.st.sk.dimlast() && okat(r, r.p)?))
    {
        return Ok(V::from(p));
    }
    if ver_or(r, FIRST_BLOCK_CONTAINER_VERSION) < FIRST_BLOCK_CONTAINER_VERSION {
        if let Some((handles, end)) = handles_before_short_tail(r) {
            for _ in 0..handles {
                r.ptr(None)?;
            }
            if r.p != end {
                return Err(bad(format!("dimension handles end at +{}", r.p)));
            }
            r.skip(dim_tail_8000::LEN);
            return Ok(V::from(p));
        }
    }
    let mut l = 34;
    if r.st.sk.dimlast() && relations_after_short_tail(r) {
        // An arc length dimension's third handle, u16 `1` and u16 `0`, then the counts of the
        // relation groups up to the first one with a relation, and that relation.
        skip_tail_handle(r, DIM_LAST_SHORT_TAIL)?;
        return Ok(V::from(p));
    }
    if r.st.sk.dimlast()
        && off(r.p, DIM_HANDLE_TAIL)
            .is_some_and(|p| r.pu16(p).is_ok_and(|n| (1..4096).contains(&n)))
        && off(r.p, DIM_HANDLE_TAIL + 2).is_some_and(|p| isdim(r, p).unwrap_or(false))
    {
        // The last dimension's handle and u16, then the first relation group's count and a
        // dimension object as its first relation.
        skip_tail_handle(r, DIM_HANDLE_TAIL)?;
        return Ok(V::from(p));
    }
    if r.st.sk.dimlast() {
        for l2 in [32_usize, 34] {
            let w = r.pu16(at_off(r.p, l2, "dim tail w")?)?;
            let relation =
                r.p.checked_add(l2)
                    .and_then(|p| p.checked_add(2))
                    .ok_or_else(|| bad("dim tail relation"))?;
            if 0 < w
                && w < 4096
                && (r.pu16(relation)? == 0xffff || r.tagged_class_at(relation).is_some())
            {
                r.skip(l2);
                return Ok(V::from(p));
            }
        }
    }
    if let Some(l2) = DIM_TAIL_LENGTHS
        .into_iter()
        .find(|&l2| off(r.p, l2).is_some_and(|p| isdim(r, p).unwrap_or(false)))
    {
        let count_at = l2.checked_sub(2).filter(|&l1| {
            DIM_TAIL_LENGTHS.contains(&l1)
                && off(r.p, l1).is_some_and(|p| r.pu16(p).is_ok_and(|n| n != 0 && n < 4096))
                && r.p
                    .checked_add(l1)
                    .and_then(|p| p.checked_sub(DIM_COUNT_LEAD_ZEROS))
                    .is_some_and(|p| r.zeros(p, DIM_COUNT_LEAD_ZEROS))
        });
        skip_tail_handle(r, count_at.unwrap_or(l2))?;
        return Ok(V::from(p));
    }
    if let Some(end) = tail_handle_end(r)? {
        // Three u16 and u16 `0`, a third handle (a 3D plane's) and zero bytes up to the next
        // dimension.
        r.skip(DIM_TAIL_WORDS);
        r.ptr(None)?;
        r.p = end;
        return Ok(V::from(p));
    }
    for l2 in [32_usize, 34, 36] {
        let next = at_off(r.p, l2, "dim tail next")?;
        if r.tagged_class_at(next).is_some() || r.eq(next, &[0xff, 0xff, 1, 0]) {
            l = l2;
            break;
        }
    }
    r.skip(l);
    Ok(V::from(p))
}

/// Whether the short tail of a sketch's last dimension at the reader's position ends before the
/// relation groups: the first group with a relation, after groups with none, which a third handle
/// and u16 `1` in the tail tell from the zero bytes of a longer one.
fn relations_after_short_tail(r: &Reader<'_>) -> bool {
    let Some(counts) = r.p.checked_add(DIM_LAST_SHORT_TAIL) else {
        return false;
    };
    let empty = (0..RELATION_GROUPS).find(|&group| {
        2_usize
            .checked_mul(group)
            .and_then(|off| counts.checked_add(off))
            .is_some_and(|p| r.pu16(p).is_ok_and(|n| n != 0))
    });
    let Some(empty) = empty else {
        return false;
    };
    let short = || {
        known_handle_at(r, r.p)
            && counts
                .checked_sub(DIM_SHORT_TAIL_WORDS.len())
                .is_some_and(|p| r.eq(p, &DIM_SHORT_TAIL_WORDS))
    };
    let Some(offset) = 2_usize.checked_mul(empty) else {
        return false;
    };
    let Some(count) = counts.checked_add(offset) else {
        return false;
    };
    r.pu16(count).is_ok_and(|n| n < 4096)
        && off(count, 2).is_some_and(|p| r.zeros(p, 8))
        && off(count, 10).is_some_and(|p| r.ffs(p, 4))
        && (empty == 0 || short())
}

/// The u16 `1` and u16 `0` after the third handle of a short tail.
const DIM_SHORT_TAIL_WORDS: [u8; 4] = [1, 0, 0, 0];

/// The bytes of a dimension tail's three u16 and u16 `0` before its third handle.
const DIM_TAIL_WORDS: usize = 8;
const DIM_TAIL_HANDLE_ZEROS: usize = 64;

/// The end of a dimension tail whose three u16 and u16 `0` are followed by a third handle
/// object (declared or tagged) and zero bytes up to the next dimension.
fn tail_handle_end(r: &Reader<'_>) -> Res<Option<usize>> {
    let at = at_off(r.p, DIM_TAIL_WORDS, "dim tail words")?;
    if !sub(at, 2).is_some_and(|p| r.zeros(p, 2)) || !objat(r, at) {
        return Ok(None);
    }
    let Some(body_end) = handle_end(r, at) else {
        return Ok(None);
    };
    for z in 0..=DIM_TAIL_HANDLE_ZEROS {
        if !r.zeros(body_end, z) {
            break;
        }
        let next = at_off(body_end, z, "dim tail end")?;
        if isdim(r, next)? {
            return Ok(Some(next));
        }
    }
    Ok(None)
}

/// Where the handle object at `at`, declared or tagged, ends.
fn handle_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let class = class_name_at(r, at).ok()??;
    let body = r.body_at(at).ok()?;
    let (len, _) = handle_body_length(r, body, &class, &[])?;
    body.checked_add(len)
}

fn skip_tail_handle(r: &mut Reader<'_>, len: usize) -> Res<()> {
    let end = at_off(r.p, len, "dim tail skip")?;
    if known_handle_at(r, r.p) {
        r.ptr(None)?;
        if r.p > end {
            return Err(bad(format!(
                "dimension tail handle past its tail at +{}",
                r.p
            )));
        }
    }
    r.p = end;
    Ok(())
}

pub(crate) fn valg3dim(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "dim u32 0")?;
    let p = r.obj(None)?;
    let ops = p
        .value()
        .and_then(|v| v.get("ops").as_list().map(<[V]>::len))
        .unwrap_or(0);
    if ops < 3 {
        r.ptr(None)?;
    }
    let w = r.pu16(r.p)?;
    let next = at_off(r.p, 2, "valg3dim next")?;
    let dimension = r.pu16(next)? == 0xffff
        || r.tagged_class_at(next)
            .is_some_and(|c| c.ends_with("Dim") || c.ends_with("Dist"));
    if r.st.sk.dimlast() && 0 < w && w < 4096 && dimension {
        return Ok(V::from(p));
    }
    r.u16()?;
    Ok(V::from(p))
}

pub(crate) fn pattcntdim(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "dim u32 0")?;
    Ok(V::from(r.obj(None)?))
}

pub(crate) fn offsetdim(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "dim u32 0")?;
    r.st.core.offdim.push(2);
    let res = r.obj(None);
    r.st.core.offdim.pop();
    Ok(V::from(res?))
}

pub(crate) fn oblist(r: &mut Reader<'_>) -> Res<V> {
    let mut n = u32::from(r.u16()?);
    if n == 0xffff {
        n = r.u32()?;
    }
    let trailers = r.st.sk.body_list();
    r.st.sk.set_body_list(false);
    let mut out = r.list_storage(n, 2, "read SLDPRT archive object list")?;
    let fillet = r.starts_fillet_list();
    let shell = fillet && r.list_owner() == Some("moShell_c");
    let mut after_face = false;
    for item in &mut out {
        if shell
            && after_face
            && r.zeros(r.p, 2)
            && off(r.p, 2).is_some_and(|p| isclass(r, p, &["moCompFace_c"]).unwrap_or(false))
        {
            // u16 `0` between two faces, not a null member.
            r.skip(2);
        }
        let at = r.p;
        let member = r.ptr(None)?;
        after_face = member.obj_class().or_else(|| member.ref_class()) == Some("moCompFace_c");
        if fillet {
            r.note_fillet_member(at, &member);
        }
        *item = V::from(member);
        if trailers && body_selector_at(r, r.p) {
            // The body's selector: a u32 count, that many identifiers, i32
            // `-1` and two u32.
            super::feature::body_selector(r)?;
        }
    }
    Ok(V::List(out))
}

/// Whether a cut list body's selector stands at `at`: its first word is
/// i32 `-1`.
pub(crate) fn body_selector_at(r: &Reader<'_>, at: usize) -> bool {
    super::feature::body_selector_len(r, at)
        .and_then(|len| at.checked_add(len)?.checked_sub(12))
        .is_some_and(|p| r.ffs(p, 4))
}

/// The bytes from a plane reference's time stamp to its box after a
/// three-handle run, u32 `0`, the version and twelve zero bytes.
const PLANE_BOX_THREE_LEAD: usize = 62;

pub(crate) fn comprefplane(r: &mut Reader<'_>) -> Res<V> {
    r.st.sk.set_ref_plane(true);
    let component = r.obj(Some(UCS))?;
    if r.st.mate
        && component
            .value()
            .is_some_and(|value| value.get("instance").as_str().is_some())
    {
        return Ok(V::map([("component", V::from(component))]));
    }
    if isclass(r, r.p, &["moFacetedData_c"])? {
        return Ok(V::map([(
            "faceted",
            V::from(r.ptr(Some(&["moFacetedData_c"]))?),
        )]));
    }
    let fid = r.u32()?;
    let ts = r.u32()?;
    if fid == 0xffff_ffff && r.back_ref_at(r.p).is_some() {
        // A back-reference to a plane written before, then the plane's frame.
        let pl = r.ptr(None)?;
        if r.zeros(r.p, 4) && r.byte(at_off(r.p, 4, "plane frame flag")?)? <= 1 {
            r.skip(4);
            planeframe(r, true)?;
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("plane", V::from(pl)),
        ]));
    }
    if fid == 0xffff_ffff {
        let pl = r.obj(Some(&["moRefPlane_c"]))?;
        let data = r.obj(None)?;
        if matches!(
            data.obj_class(),
            Some("moAbsoluteRefPlnData_c" | "moFixedRefPlnData_c")
        ) && r.zeros(r.p, 4)
            && r.byte(at_off(r.p, 4, "plane frame flag")?)? <= 1
        {
            r.skip(4);
            planeframe(r, true)?;
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("plane", V::from(pl)),
        ]));
    }
    if compact_mirror_plane_follows(r) {
        let plane = compact_mirror_plane(r)?;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("mirror", plane),
        ]));
    }
    let box_lead = if off(r.p, plane_box_9000::SENTINELS)
        .is_some_and(|p| r.eq(p, &plane_box_9000::SENTINELS_VALUE))
        && off(r.p, plane_box_9000::ZERO).is_some_and(|p| {
            r.pu32(p)
                .is_ok_and(|zero| zero == plane_box_9000::ZERO_VALUE)
        }) {
        PLANE_BOX_LEADS
            .into_iter()
            .find(|&lead| off(r.p, lead).is_some_and(|p| box_plane_at(r, p).unwrap_or(false)))
            .or_else(|| {
                (before_handle_gap(r)
                    && off(r.p, plane_box_9000::VERSION).is_some_and(|p| isver(r, p))
                    && off(r.p, plane_box_9000::LEN)
                        .is_some_and(|p| box_plane_at(r, p).unwrap_or(false)))
                .then_some(plane_box_9000::LEN)
            })
    } else if !off(r.p, 30).is_some_and(|p| r.eq(p, &M12345))
        && off(r.p, 42).is_some_and(|p| r.zeros(p, 4))
        && off(r.p, 46).is_some_and(|p| isver(r, p))
        && off(r.p, PLANE_BOX_VALUED_LEAD).is_some_and(|p| box_plane_at(r, p).unwrap_or(false))
    {
        Some(PLANE_BOX_VALUED_LEAD)
    } else if off(r.p, 30).is_some_and(|p| r.eq(p, &M12345))
        && off(r.p, 42).is_some_and(|p| r.zeros(p, 4))
        && off(r.p, 46).is_some_and(|p| isver(r, p))
        && off(r.p, 50).is_some_and(|p| r.zeros(p, 12))
        && off(r.p, PLANE_BOX_THREE_LEAD).is_some_and(|p| box_plane_at(r, p).unwrap_or(false))
    {
        Some(PLANE_BOX_THREE_LEAD)
    } else if off(r.p, 30).is_some_and(|p| r.eq(p, &M12345))
        && off(r.p, 42).is_some_and(|p| r.zeros(p, 4))
        && off(r.p, 46).is_some_and(|p| isver(r, p))
        && off(r.p, 50).is_some_and(|p| r.zeros(p, 12))
        && off(r.p, PLANE_BOX_THREE_LEAD).is_some_and(|p| r.ffs(p, 4))
        && off(r.p, PLANE_BOX_THREE_LEAD + 4).is_some_and(|p| box_plane_at(r, p).unwrap_or(false))
    {
        // An end target's plane: i32 `-1` after the twelve zero bytes.
        Some(PLANE_BOX_THREE_LEAD + 4)
    } else if r.eq(r.p, &[0, 0, 1, 0])
        || (r.zeros(r.p, 4) && off(r.p, 4).is_some_and(|p| r.eq(p, &[0, 0, 1, 0])))
    {
        context_plane_box_lead(r)
    } else {
        None
    };
    if let Some(lead) = box_lead {
        let end = at_off(r.p, lead, "box plane end")?;
        if let Some(chain) =
            (r.p..end).find(|&q| isclass(r, q, &["moContextChainComponent_c"]).unwrap_or(false))
        {
            // An in-context plane's fields hold a component chain, whose objects take map indices.
            r.jump(chain)?;
            r.jump(end)?;
        } else {
            r.p = end;
        }
        let bx = f64s(r, 4)?;
        let pn = f64s(r, 6)?;
        frame(r, "box plane")?;
        if r.st.sk.end_direction() && r.zeros(r.p, END_DIRECTION_PLANE_TAIL) {
            // An end specification's direction plane: its zero bytes, then the end
            // specification's own bytes.
            r.end_direction = frame_vector(&pn);
            r.skip(END_DIRECTION_PLANE_TAIL);
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("box", bx),
                ("plane", pn),
            ]));
        }
        let mut z = r.zero_run(r.p, PLANE_BOX_TAIL_REACH);
        if let Some(prev) = z.checked_sub(1).filter(|&prev| {
            !off(r.p, z).is_some_and(|p| objat(r, p)) && off(r.p, prev).is_some_and(|p| objat(r, p))
        }) {
            // The next object's tag opens with a zero byte.
            z = prev;
        }
        let offset_lead = if r.ver.is_none_or(|v| v >= 16000) {
            END_OFFSET_LEAD
        } else {
            0
        };
        let z_at = at_off(r.p, z, "box plane tail z")?;
        if objat(r, z_at)
            || z_at == r.len()
            || (r.pu16(z_at).is_ok_and(|n| n != 0)
                && off(z_at, 2).is_some_and(|p| r.eq(p, &STRING_MARKER)))
        {
            // Zero bytes before the next object, or before a counted list of names.
            r.skip(z);
        } else if r.st.end_target
            && z >= offset_lead
            && r.pf64(z_at).is_ok_and(|v| v.is_finite() && v != 0.0)
            && off(z_at, 8).is_some_and(|p| r.zeros(p, 4))
            && off(z_at, 12).is_some_and(|p| objat(r, p))
        {
            // The end condition's offset fields follow the zero bytes.
            r.skip(
                z.checked_sub(offset_lead)
                    .ok_or_else(|| bad("box plane end offset skip"))?,
            );
        } else if r
            .pu16(z_at)
            .is_ok_and(|n| (1..=PLANE_TAIL_COUNT_MAX).contains(&n))
            && off(z_at, 2).is_some_and(|p| objat(r, p))
        {
            r.skip(at_off(z, 2, "box plane skip")?);
        } else if let Some(n) = (1..=PLANE_TAIL_WORDS).find(|&n| {
            (0..n).all(|i| {
                4_usize
                    .checked_mul(i)
                    .and_then(|off| z_at.checked_add(off))
                    .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= PLANE_TAIL_WORDS_MAX))
            }) && !r.zeros(z_at, 4)
                && 4_usize
                    .checked_mul(n)
                    .and_then(|off| z_at.checked_add(off))
                    .is_some_and(|p| objat(r, p))
        }) {
            // Up to four u32 words before the next object.
            r.skip(
                4_usize
                    .checked_mul(n)
                    .and_then(|off| z.checked_add(off))
                    .ok_or_else(|| bad("box plane words skip"))?,
            );
        } else if r.byte(r.p)? <= 1 && off(r.p, PLANE_BOX_VALUES_TAIL).is_some_and(|p| objat(r, p))
        {
            r.skip(1);
            f64s(r, 9)?;
            r.skip(1);
        } else if let Some(end) = plane_count_value_tail(r, z_at)? {
            // A small u32, an f64 and zero bytes up to the next object.
            r.p = end;
        } else if let Some(end) = plane_value_pair_tail(r, r.p) {
            // Zero bytes, two f64 and zero bytes up to the next object.
            r.p = end;
        } else if z >= 4
            && r.st.sk.uptoface_target()
            && super::endspec::uptoface_tail_at(r, z_at)
            && off(z_at, super::endspec::UPTOFACE_TAIL).is_some_and(|p| objat(r, p))
        {
            // An up-to-face target's plane: the block's u32 `0` and its tail follow.
            r.skip(
                z.checked_sub(4)
                    .ok_or_else(|| bad("box plane uptoface skip"))?,
            );
        } else if let Some(end) = plane_flag_value_tail(r, z_at) {
            // Byte `1`, two zero bytes, an f64 and zero bytes up to the next
            // object.
            r.p = end;
        } else if let Some(end) = z_at.checked_add(PLANE_FLAG_TAIL_REACH).and_then(|reach| {
            (z_at..reach).find(|&q| {
                objat(r, q)
                    && sub(q, z_at).is_some_and(|len| r.slice(z_at, len).iter().all(|&b| b <= 1))
            })
        }) {
            // Flag bytes `0` and `1` up to the next object.
            r.jump(end)?;
        } else if r.st.core.framed {
            // The plane's zero bytes; the framed block's scan reads the owner's values after them.
            r.skip(z);
        } else if let Some(z) = (MATE_TAIL_GAP..=PLANE_TAIL_ZEROS).find(|&z| {
            r.st.mate && r.zeros(r.p, z) && off(r.p, z).is_some_and(|p| r.eq(p, &MATE_TAIL_STRINGS))
        }) {
            // Zero bytes up to the mate's sixteen bytes and its two empty strings.
            r.skip(
                z.checked_sub(MATE_TAIL_GAP)
                    .ok_or_else(|| bad("box plane mate tail skip"))?,
            );
        } else if r.zeros(r.p, value_tail::LEN)
            && off(r.p, value_tail::LEN).is_some_and(|p| objat(r, p))
        {
            // The plane's zero bytes run past the zero-byte scan to the next object.
            r.skip(value_tail::LEN);
        } else if plane_value_tail_at(r, r.p) {
            // Eleven f64 values and a zero byte before the next object, which no field counts.
            r.layout_assumptions
                .push(PLANE_VALUE_TAIL_ASSUMED.to_owned());
            r.skip(value_tail::LEN);
        } else if let Some(end) = context_frame_tail_end(r, r.p) {
            r.p = end;
            if off(r.p, 2).is_some_and(|p| super::refs::hop_at(r, p)) {
                // The identity hops of the plane's faces and edges, then zero bytes.
                for _ in 0..2 {
                    let count = r.u16()?;
                    if count > CONTEXT_FRAME_HOPS {
                        return Err(bad(format!("box plane hop count at +{}", r.p)));
                    }
                    super::feature::ptrs(r, usize::from(count))?;
                }
                let Some(next) = object_after_zeros(r, r.p, CONTEXT_FRAME_TAIL_ZEROS) else {
                    return Err(bad(format!("box plane hop tail at +{}", r.p)));
                };
                r.p = next;
            }
        } else {
            return Err(bad(format!("box plane tail at +{}", r.p)));
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("box", bx),
            ("plane", pn),
        ]));
    }
    if off(r.p, 30).is_some_and(|p| r.eq(p, &M12345))
        && (r.st.sk.mirror()
            || (off(r.p, 62).is_some_and(|p| r.ffs(p, 4))
                && !off(r.p, 66).is_some_and(|p| r.eq(p, &[0, 0]))))
    {
        r.expect_bytes(&[0, 0], "plane u16 0")?;
        r.u32()?;
        r.u16()?;
        r.expect_bytes(&[0, 0], "mirror plane null")?;
        r.skip(20);
        r.expect_bytes(&M12345, "mirror plane -12345")?;
        if r.u32()? > MIRROR_PLANE_WORD_MAX {
            return Err(bad("mirror plane word after -12345"));
        }
        version_tail(r)?;
        let pn = box_plane(r)?;
        r.expect_zeros(21, "mirror plane 21 zero")?;
        if let Some(k) = (1..=MIRROR_PLANE_PAD)
            .find(|&k| r.st.mate && r.zeros(r.p, k) && off(r.p, k).is_some_and(|p| objat(r, p)))
        {
            // In a mate, further zero bytes up to the next object.
            r.skip(k);
        }
        if let Some(q) = r.p.checked_add(MIRROR_PLANE_VALUES).and_then(|reach| {
            (r.p..reach).find(|&q| {
                r.st.mate
                    && r.eq(q, &MATE_TAIL_STRINGS)
                    && sub(q, MATE_TAIL_GAP).is_some_and(|p| r.zeros(p, MATE_TAIL_GAP))
            })
        }) {
            // In a mate, further values up to the mate's sixteen bytes and two strings.
            r.p = sub_at(q, MATE_TAIL_GAP, "mirror plane mate tail")?;
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("mirror", pn),
        ]));
    }
    if off(r.p, 30).is_some_and(|p| r.eq(p, &M12345))
        || (off(r.p, 30).is_some_and(|p| r.eq(p, &M12345[..8]))
            && off(r.p, 38).is_some_and(|p| r.zeros(p, 4))
            && off(r.p, 46).is_some_and(|p| r.zeros(p, 18)))
        || (off(r.p, 42).is_some_and(|p| r.zeros(p, 4))
            && off(r.p, 46).is_some_and(|p| isver(r, p))
            && off(r.p, 62).is_some_and(|p| r.ffs(p, 4)))
    {
        r.expect_bytes(&[0, 0], "plane u16 0")?;
        let outer = std::mem::replace(&mut r.st.reference.plane_tail, true);
        let t = cseh_tail(r, false);
        r.st.reference.plane_tail = outer;
        let t = t?;
        if box_plane_at(r, r.p)? {
            let plane = box_plane(r)?;
            let run = r.zero_run(r.p, r.len());
            r.p = object_after_zeros(r, r.p, run).unwrap_or(at_off(r.p, run, "box plane run")?);
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("tail", t),
                ("plane", plane),
            ]));
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("tail", t),
        ]));
    }
    if referenced_frame_at(r, r.p) {
        let plane = r.ptr(None)?;
        r.u32()?;
        planeframe(r, false)?;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("plane", V::from(plane)),
        ]));
    }
    r.expect_bytes(&[0, 0], "plane u16 0")?;
    let plane = r.u16()?;
    if r.st.mate && mate_selection_start(r, r.p) == Some(r.p) {
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("plane", V::from(plane)),
        ]));
    }
    r.expect_bytes(&[0, 0], "plane u16 0 b")?;
    if r.pu16(r.p)? <= 1
        && off(r.p, 2)
            .is_some_and(|p| isclass(r, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        // u16 `1` (or `0`) and the plane's context chain.
        r.skip(2);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        if r.zeros(r.p, 12) && off(r.p, 12).is_some_and(|p| r.ffs(p, 4)) {
            r.skip(16);
        }
        let backed_up =
            r.p.checked_add(2)
                .and_then(|p| r.tagged_class_at(p))
                .is_some_and(|class| class.ends_with("BackedUpData_c"));
        if r.zeros(r.p, 2) && backed_up {
            // u16 `0`, the plane's backed-up geometry, zero bytes and its name.
            r.skip(2);
            let backup = r.ptr(None)?;
            let Some(name) = r.string_after_zeros(r.p, CONTEXT_PLANE_NAME_LEAD) else {
                return Err(bad(format!("in-context plane name at +{}", r.p)));
            };
            r.p = name;
            let name = r.cstring()?;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("plane", V::from(plane)),
                ("backup", V::from(backup)),
                ("name", V::Str(name)),
            ]));
        }
        box_plane(r)?;
        if r.zeros(r.p, CONTEXT_PLANE_SHORT_TAIL)
            && off(r.p, CONTEXT_PLANE_SHORT_TAIL).is_some_and(|p| objat(r, p))
        {
            // The context plane ends with zero bytes before the next object.
            r.skip(CONTEXT_PLANE_SHORT_TAIL);
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("plane", V::from(plane)),
            ]));
        }
        if let Some(z) = context_plane_word_end(r) {
            // Zero bytes and u32 `1`, then the next object.
            r.skip(at_off(z, 4, "context plane skip")?);
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("plane", V::from(plane)),
            ]));
        }
        let mut x = vec![0; 31];
        x.push(1);
        x.extend_from_slice(&[0; 15]);
        r.expect_bytes(&x, "in-context plane 31 zero, 1, 15 zero")?;
    }
    planeframe(r, false)?;
    Ok(V::map([
        ("fid", V::from(fid)),
        ("ts", V::from(ts)),
        ("plane", V::from(plane)),
    ]))
}

const CONTEXT_PLANE_NAME_LEAD: usize = 16;
const CONTEXT_PLANE_SHORT_TAIL: usize = 25;

const PLANE_BOX_LEADS: [usize; 2] = [54, 52];
/// A box-form plane frame: four f64 (the box), a point and a normal, a flag
/// byte, three or twelve f64 and f64 `1`; returns the point and normal.
pub(crate) fn box_plane(r: &mut Reader<'_>) -> Res<V> {
    f64s(r, 4)?;
    let pn = f64s(r, 6)?;
    frame(r, "box plane")?;
    Ok(pn)
}

pub(crate) fn frame_vector(frame: &V) -> Option<[f64; 3]> {
    let V::List(values) = frame else {
        return None;
    };
    let [_, _, _, V::F(x), V::F(y), V::F(z)] = values.as_slice() else {
        return None;
    };
    Some([*x, *y, *z])
}

/// The first handle block in `reach` that can stand before a line: three i32 `-12345`, u32 `0`,
/// the version, twelve zero bytes and i32 `-1`.
fn line_handle_in(r: &Reader<'_>, mut reach: std::ops::Range<usize>) -> Option<usize> {
    reach.find(|&q| {
        three_sentinel_head_at(r, q) && off(q, sentinel_box::BOX).is_some_and(|p| r.ffs(p, 4))
    })
}

/// The unit direction of the line whose handle block starts within
/// [`PLANE_LINE_REACH`] bytes, before any object, and where the line's
/// range, point and direction end.
pub(crate) fn line_after_handle(r: &Reader<'_>) -> Option<([f64; 3], usize)> {
    let reach = r.p.checked_add(PLANE_LINE_REACH)?;
    let run = line_handle_in(r, r.p..reach)?;
    let at = run.checked_add(PLANE_LINE_HANDLE)?;
    let value = |index: usize| {
        8_usize
            .checked_mul(index)
            .and_then(|d| at.checked_add(d))
            .and_then(|p| r.pf64(p).ok())
            .filter(|value| value.is_finite())
    };
    let line = [value(5)?, value(6)?, value(7)?];
    let length = line.iter().map(|value| value * value).sum::<f64>();
    ((length - 1.0).abs() <= EPS_UNIT_LINE)
        .then(|| at.checked_add(LINE_RANGE_AND_FRAME).map(|end| (line, end)))
        .flatten()
}

/// The bytes of a line's range (two f64), point and direction.
const LINE_RANGE_AND_FRAME: usize = 64;
const EPS_UNIT_LINE: f64 = 1.0e-9;

/// Where a box-form plane starts when its handle block holds three values in
/// place of the i32 `-12345` run.
const PLANE_BOX_VALUED_LEAD: usize = 66;

const PLANE_CONTEXT_REACH: usize = 128;

const PLANE_BOX_FRAME: usize = 80;

const PLANE_BOX_LIMIT: f64 = 1.0e6;

/// The bytes from the reader's position to the box of an in-context plane: fields up to a
/// handle block with three values, u32 `0`, the version and twelve zero bytes, then the box, or
/// i32 `-1` and the box in a derived part.
pub(crate) fn context_plane_box_lead(r: &Reader<'_>) -> Option<usize> {
    let reach = r.p.checked_add(PLANE_CONTEXT_REACH)?;
    (r.p..reach).find_map(|q| {
        if !(off(q, 12).is_some_and(|p| r.zeros(p, 4))
            && off(q, 16).is_some_and(|p| isver(r, p))
            && off(q, 20).is_some_and(|p| r.zeros(p, 12)))
        {
            return None;
        }
        let p32 = q.checked_add(32)?;
        if box_plane_at(r, p32).unwrap_or(false) {
            p32.checked_sub(r.p)
        } else if r.ffs(p32, 4) && off(q, 36).is_some_and(|p| box_plane_at(r, p).unwrap_or(false)) {
            q.checked_add(36)?.checked_sub(r.p)
        } else {
            None
        }
    })
}

/// Whether a box-form plane frame starts at `at`: four non-zero box values,
/// its flag byte after the box, point and normal, and f64 `1` after the
/// flag's f64 values.
pub(crate) fn box_plane_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let Some(frame_at) = at.checked_add(PLANE_BOX_FRAME) else {
        return Ok(false);
    };
    if frame_end(r, frame_at).is_none() {
        return Ok(false);
    }
    for i in 0..4 {
        let p = 8_usize
            .checked_mul(i)
            .and_then(|off| at.checked_add(off))
            .ok_or_else(|| bad("box plane offset"))?;
        let value = r.pf64(p)?;
        if !value.is_finite() || value == 0.0 || value.abs() > PLANE_BOX_LIMIT {
            return Ok(false);
        }
    }
    Ok(true)
}
const MATE_TAIL_GAP: usize = 16;
const MATE_TAIL_STRINGS: [u8; 8] = [0xff, 0xfe, 0xff, 0, 0xff, 0xfe, 0xff, 0];
const MIRROR_PLANE_VALUES: usize = 96;
const MIRROR_PLANE_WORD_MAX: u32 = 2;
const MIRROR_PLANE_PAD: usize = 8;
/// A box-form plane's tail of a byte, nine f64 and a byte.
const PLANE_BOX_VALUES_TAIL: usize = 74;
const PLANE_TAIL_WORD_MAX: u32 = 8;
/// The most zero bytes between that f64 and the next object.
const PLANE_TAIL_ZEROS: usize = 64;

/// The end of a box plane tail at `at`: a small u32, an f64 and zero bytes
/// up to the next object.
fn plane_count_value_tail(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    if !(1..=PLANE_TAIL_WORD_MAX).contains(&r.pu32(at)?) {
        return Ok(None);
    }
    let Some(from) = at.checked_add(12) else {
        return Ok(None);
    };
    Ok((0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && off(from, z).is_some_and(|p| objat(r, p)))
        .and_then(|z| from.checked_add(z)))
}

fn plane_value_pair_tail(r: &Reader<'_>, at: usize) -> Option<usize> {
    let value = |q: usize| {
        r.pf64(q)
            .is_ok_and(|v| (PLANE_VALUE_MIN..=PLANE_VALUE_MAX).contains(&v.abs()))
    };
    let reach = at.checked_add(PLANE_TAIL_ZEROS)?;
    let q = (at..reach).find(|&q| {
        sub(q, at).is_some_and(|len| r.zeros(at, len)) && value(q) && off(q, 8).is_some_and(value)
    })?;
    let from = q.checked_add(16)?;
    (0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && off(from, z).is_some_and(|p| objat(r, p)))
        .and_then(|z| from.checked_add(z))
}

const END_OFFSET_LEAD: usize = 4;

const PLANE_TAIL_COUNT_MAX: u16 = 16;
const PLANE_TAIL_WORDS: usize = 4;
const PLANE_TAIL_WORDS_MAX: u32 = 0x1_0000;
const PLANE_VALUE_MIN: f64 = 1.0e-9;
const PLANE_VALUE_MAX: f64 = 1.0e6;

/// The end of a box-form plane's tail of byte `1`, two zero bytes, an f64
/// and zero bytes up to the next object, when one starts at `at`.
fn plane_flag_value_tail(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &[1, 0, 0])
        || !off(at, 3).is_some_and(|p| r.pf64(p).is_ok_and(|v| v.is_finite() && v != 0.0))
    {
        return None;
    }
    let from = at.checked_add(11)?;
    (0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && off(from, z).is_some_and(|p| objat(r, p)))
        .and_then(|z| from.checked_add(z))
        .or_else(|| {
            (0..=PLANE_TAIL_ZEROS).find_map(|z| {
                let word = from.checked_add(z)?;
                let after = word.checked_add(4)?;
                (r.zeros(from, z) && r.eq(word, &[1, 0, 0, 0]))
                    .then(|| {
                        (0..=PLANE_FLAG_TAIL_REACH).find(|&t| {
                            r.zeros(after, t)
                                && off(after, t)
                                    .is_some_and(|p| objat(r, p) && !false_context_tag_at(r, p))
                        })
                    })
                    .flatten()
                    .and_then(|t| after.checked_add(t))
            })
        })
}

const CONTEXT_FRAME_LEAD: usize = 31;
/// The zero bytes between that frame's lead byte `1` and its flag byte.
const CONTEXT_FRAME_GAP: usize = 15;
/// The most zero bytes after the trailer's last u32 before the next object.
const CONTEXT_FRAME_TAIL_ZEROS: usize = 12;

const CONTEXT_FRAME_WORD_MAX: u32 = 8;
const CONTEXT_FRAME_HOPS: u16 = 256;

/// Where an in-context box plane's tail ends: 31 zero bytes, byte `1`, fifteen zero bytes, a frame
/// (a flag byte, twelve f64 or three, f64 `1`), three zero bytes, a u32 kind, i32 `-1`, u32 `0`
/// and an identifier, then a small u16 before a contour chooser, or a small u32 and zero bytes
/// before the next object or the identity hop lists. A second frame can follow the first: a zero
/// byte, u16 `1`, the frame and one zero byte in place of the three.
fn context_frame_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let lead_at = at.checked_add(CONTEXT_FRAME_LEAD)?;
    let gap_at = lead_at.checked_add(1)?;
    let flag_at = gap_at.checked_add(CONTEXT_FRAME_GAP)?;
    if !(r.zeros(at, CONTEXT_FRAME_LEAD)
        && r.byte(lead_at).ok()? == 1
        && r.zeros(gap_at, CONTEXT_FRAME_GAP))
    {
        return None;
    }
    let first = frame_end(r, flag_at)?;
    let words = if r.eq(first, &SECOND_FRAME_LEAD) {
        // A second frame, then a zero byte.
        let second = frame_end(r, first.checked_add(SECOND_FRAME_LEAD.len())?)?;
        if !r.zeros(second, 1) {
            return None;
        }
        second.checked_add(1)?
    } else if r.zeros(first, 3) {
        first.checked_add(3)?
    } else {
        return None;
    };
    if !(r.pu32(words).ok()? <= 8
        && off(words, 4).is_some_and(|p| r.ffs(p, 4))
        && off(words, 8).is_some_and(|p| r.zeros(p, 4)))
    {
        return None;
    }
    let after = words.checked_add(16)?;
    if r.pu16(after)
        .is_ok_and(|n| (1..=CONTEXT_FRAME_WORD_MAX).contains(&u32::from(n)))
        && off(after, 2).is_some_and(|p| objat(r, p))
    {
        return after.checked_add(2);
    }
    if r.pu32(after).ok()? > CONTEXT_FRAME_WORD_MAX {
        return None;
    }
    let after_4 = after.checked_add(4)?;
    if r.pu16(after_4)
        .is_ok_and(|n| (1..=CONTEXT_FRAME_HOPS).contains(&n))
        && off(after, 6).is_some_and(|p| super::refs::hop_at(r, p))
    {
        return Some(after_4);
    }
    (0..=CONTEXT_FRAME_TAIL_ZEROS)
        .find(|&z| r.zeros(after_4, z) && off(after_4, z).is_some_and(|p| objat(r, p)))
        .and_then(|z| after_4.checked_add(z))
}

/// Whether the tag at `at` reads as a `moContextChainComponent_c` only because its first byte is a
/// zero byte before the tag of an object at `at + 1`.
fn false_context_tag_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 1)
        && r.tagged_class_at(at)
            .is_some_and(|c| &**c == "moContextChainComponent_c")
        && off(at, 1).is_some_and(|p| objat(r, p))
}

/// The most zero bytes before the u32 `1` that can end an in-context plane before the next object.
const CONTEXT_PLANE_WORD_LEAD: usize = 40;

/// The zero bytes before the u32 `1` that can end an in-context plane when the next object follows
/// that word at once.
fn context_plane_word_end(r: &Reader<'_>) -> Option<usize> {
    (0..=CONTEXT_PLANE_WORD_LEAD).find(|&z| {
        r.zeros(r.p, z)
            && off(r.p, z)
                .is_some_and(|p| r.eq(p, &[1, 0, 0, 0]) && off(p, 4).is_some_and(|q| objat(r, q)))
    })
}

const PLANE_FLAG_TAIL_REACH: usize = 16;
const PLANE_BOX_TAIL_REACH: usize = 64;

const PLANE_VALUE_TAIL_VALUES: usize = value_tail::ZERO / 8;

const PLANE_VALUE_TAIL_ASSUMED: &str =
    "a box-form plane writes eleven f64 values and a zero byte after its frame, and no field states how many values follow";

/// Whether a box-form plane's value tail stands at `at`: one value of at least
/// [`PLANE_VALUE_MIN`], every value within the plane's value range, and the next
/// object at once behind the zero byte.
fn plane_value_tail_at(r: &Reader<'_>, at: usize) -> bool {
    let mut valued = false;
    (0..PLANE_VALUE_TAIL_VALUES).all(|i| {
        8_usize
            .checked_mul(i)
            .and_then(|off| at.checked_add(off))
            .is_some_and(|p| {
                r.pf64(p).is_ok_and(|v| {
                    let magnitude = v.abs();
                    valued |= magnitude >= PLANE_VALUE_MIN;
                    v.is_finite() && magnitude <= PLANE_VALUE_MAX
                })
            })
    }) && valued
        && off(at, value_tail::ZERO).is_some_and(|p| r.zeros(p, 1))
        && off(at, value_tail::LEN).is_some_and(|p| objat(r, p))
}

/// Whether a second frame starts at `at`: `00 01 00` and a flagged frame.
fn second_frame_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &SECOND_FRAME_LEAD)
        && at
            .checked_add(SECOND_FRAME_LEAD.len())
            .is_some_and(|p| frame_end(r, p).is_some())
}

/// Whether a back-reference to a plane, a u32 and a flagged frame start at `at`.
fn referenced_frame_at(r: &Reader<'_>, at: usize) -> bool {
    r.back_ref_at(at).is_some()
        && r.tag_end(at)
            .checked_add(4)
            .is_some_and(|p| frame_end(r, p).is_some())
}

pub(crate) fn planeframe(r: &mut Reader<'_>, short: bool) -> Res<V> {
    if r.eq(r.p, &[1, 0, 0, 0])
        && super::feature::component_transform::component_transforms_at(r, r.p)
    {
        // A transform head (u32 `1` and words), the component transforms and the face geometry.
        return super::feature::component_transform::component_transforms(r);
    }
    if r.eq(r.p, &[1, 0])
        && frame_end(r, r.p).is_none()
        && off(r.p, 2).is_some_and(|p| frame_end(r, p).is_some())
    {
        // u16 `1` before the flag byte, as the second frame writes it.
        r.skip(2);
    }
    frame(r, "plane frame")?;
    if second_frame_at(r, r.p) {
        r.skip(SECOND_FRAME_LEAD.len());
        return planeframe(r, short);
    }
    planetrailer(r, short)?;
    Ok(V::None)
}

/// The bytes of a plane trailer after its kind and before its last word or its hop lists.
const PLANE_TRAILER_AFTER_KIND: usize = 12;
const PLANE_TRAILER_BLOCK_WORD: u32 = 3;
const PLANE_TRAILER_BLOCK_ZEROS: usize = 16;

const PLANE_FACE_REACH: usize = 700;

fn planetrailer(reader: &mut Reader<'_>, short: bool) -> Res<()> {
    let at = reader.p;
    if reader.zeros(at, 8) {
        // An f64 and the in-context face's geometry up to its trailer or the next object.
        reader.skip(8);
        let reach = at_off(reader.p, PLANE_FACE_REACH, "plane face reach")?;
        if super::feature::geo_end_found(reader, reader.p, reach) {
            super::feature::geo_frame(reader, PLANE_FACE_REACH)?;
        } else {
            let Some(next) = super::feature::next_object_tag(reader, reader.p)? else {
                return Err(bad(format!("plane face geometry at +{}", reader.p)));
            };
            reader.jump(next)?;
        }
        return Ok(());
    }
    if let Some(lead) = [1_usize, 3].into_iter().find(|&lead| {
        reader.zeros(at, lead)
            && off(at, lead).is_some_and(|p| reader.byte(p).is_ok_and(|kind| matches!(kind, 2..=4)))
            && at
                .checked_add(lead)
                .and_then(|p| p.checked_add(1))
                .is_some_and(|p| reader.zeros(p, 1))
            && at
                .checked_add(lead)
                .and_then(|p| p.checked_add(2))
                .is_some_and(|p| objat(reader, p))
    }) {
        // One or three zero bytes, the kind byte and a zero byte before the next object.
        reader.skip(at_off(lead, 2, "plane trailer skip")?);
        return Ok(());
    }
    let Some((_, kind_end)) = PLANE_TRAILER_LEADS
        .into_iter()
        .find_map(|lead| plane_trailer(reader.b, at, lead))
    else {
        return Err(bad(format!("plane trailer at +{at}")));
    };
    reader.p = at_off(
        kind_end,
        PLANE_TRAILER_AFTER_KIND,
        "plane trailer after kind",
    )?;
    if short {
        if reader.zeros(reader.p, 12) {
            reader.skip(12);
            return Ok(());
        }
        reader.u32()?;
        if (1..=CONTOUR_HOP_LIMIT).contains(&reader.pu16(reader.p)?)
            && off(reader.p, 2).is_some_and(|p| objat(reader, p))
        {
            for _ in 0..2 {
                let count = reader.u16()?;
                for _ in 0..count {
                    reader.ptr(None)?;
                }
            }
            if reader.zeros(reader.p, 4) && off(reader.p, 4).is_some_and(|p| objat(reader, p)) {
                reader.skip(4);
            }
            return Ok(());
        }
        if reader.pu32(sub_at(reader.p, 4, "plane trailer word")?)? == PLANE_TRAILER_BLOCK_WORD
            && reader.zeros(reader.p, PLANE_TRAILER_BLOCK_ZEROS)
        {
            // The trailer ends at its u32 `3` before the owner block's zero bytes.
            return Ok(());
        }
        if reader.zeros(reader.p, 4) && off(reader.p, 4).is_some_and(|p| objat(reader, p)) {
            // u32 `0` and the next object, with no u32 `1`.
            reader.skip(4);
            return Ok(());
        }
        reader.expect_bytes(&[0, 0, 0, 0, 1, 0, 0, 0], "plane trailer 0 1")?;
        return Ok(());
    }
    if off(reader.p, 2)
        .is_some_and(|p| isclass(reader, p, &["moContourChooser_c"]).unwrap_or(false))
    {
        reader.u16()?;
        reader.ptr(None)?;
        // The next object can follow the chooser at once, with no count, hops or zero bytes.
        if objat(reader, reader.p) {
            return Ok(());
        }
        let count = reader.u16()?;
        for _ in 0..count {
            reader.ptr(None)?;
        }
        super::feature::chooser_end(reader, "plane trailer chooser zero")?;
        return Ok(());
    }
    let word = reader.pu16(at_off(reader.p, 2, "plane trailer word")?)?;
    let nok = reader.pu16(reader.p)? != 0 && tagword(word);
    if !nok {
        reader.u32()?;
    }
    let count = reader.u16()?;
    for _ in 0..count {
        reader.ptr(None)?;
    }
    let mask = reader.u16()?;
    for _ in 0..mask {
        reader.ptr(None)?;
    }
    if !nok && count == 0 && mask == 0 {
        for zeros_ in [0_usize, 2, 6, 8] {
            if zeros0(reader, reader.p, zeros_)
                && off(reader.p, zeros_).is_some_and(|p| objat(reader, p))
            {
                reader.skip(zeros_);
                return Ok(());
            }
        }
        // A block definition's identity (a 16-byte GUID and a u32) stands before the zero bytes.
        for zeros_ in BLOCK_DEFINITION_ZEROS {
            let at = at_off(
                reader.p,
                block_identity::LEN,
                "plane trailer block identity",
            )?;
            if zeros0(reader, at, zeros_) && off(at, zeros_).is_some_and(|p| objat(reader, p)) {
                reader.skip(at_off(
                    block_identity::LEN,
                    zeros_,
                    "plane trailer block identity skip",
                )?);
                return Ok(());
            }
        }
        if closing_back_reference_ends_stream(reader) {
            reader.layout_assumptions.push(
                "plane trailer: assume the closing back-reference ends the stream".to_owned(),
            );
            reader.ptr(None)?;
            if reader.zeros(reader.p, 4) && reader.p.checked_add(4) == Some(reader.len()) {
                reader.skip(4);
            }
            return Ok(());
        }
    }
    if !nok && (count != 0 || mask != 0) && objat(reader, reader.p) {
        return Ok(());
    }
    if reader.back_ref_at(reader.p).is_some() && objat(reader, reader.tag_end(reader.p)) {
        // A back-reference before the next object.
        reader.ptr(None)?;
        return Ok(());
    }
    reader.expect_zeros(if nok { 2 } else { 4 }, "plane trailer zero")
}

/// Whether the closing back-reference of a plane trailer whose hop lists are empty ends the
/// stream: it is the last two bytes, or the four zero bytes a stream can write after its last
/// object follow it (open item EV-24). The caller reports the reading as a layout assumption.
fn closing_back_reference_ends_stream(r: &Reader<'_>) -> bool {
    let end = r.tag_end(r.p);
    r.back_ref_at(r.p).is_some()
        && (end == r.len() || (r.zeros(end, 4) && end.checked_add(4) == Some(r.len())))
}

pub(crate) fn region(r: &mut Reader<'_>) -> Res<V> {
    let l = r.ptr(None)?;
    let start = at_off(r.p, 30, "region tail start")?;
    let end = at_off(r.p, 38, "region tail end")?;
    let tail_marker = (start..end).any(|q| {
        (r.eq(q, &[3, 0, 0, 0]) || r.eq(q, &[7, 0, 0, 0]))
            && off(q, 4).is_some_and(|p| r.byte(p).is_ok_and(|b| b <= 1))
    });
    if !r.zeros(r.p, 30) || tail_marker {
        return Ok(V::List(vec![V::from(l), V::List(Vec::new())]));
    }
    r.expect_zeros(30, "region 30 zero")?;
    r.u32()?;
    r.u32()?;
    let mut chains = Vec::new();
    while isclass(r, r.p, &["moSketchChain_c"])? {
        chains.push(V::from(r.ptr(None)?));
    }
    Ok(V::List(vec![V::from(l), V::List(chains)]))
}

const CHAIN_TAIL_ZEROS: usize = 12;
const CHAIN_PAIRS: u32 = 4096;

pub(crate) fn chain(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let mut ids = Vec::new();
    for _ in 0..n {
        ids.push(r.u32()?);
    }
    let k = r.u16()?;
    if k > 4096 {
        return Err(bad("chain k count"));
    }
    for _ in 0..k {
        r.u32()?;
    }
    for _ in 0..6 {
        r.u32()?;
    }
    r.cstring()?;
    let h = r.u16()?;
    for _ in 0..h {
        r.ptr(None)?;
    }
    let contour = r.u32()?;
    let pairs = r.u32()?;
    if pairs > CHAIN_PAIRS {
        return Err(bad(format!("chain pair count at +{}", r.p)));
    }
    for _ in 0..pairs {
        r.u32()?;
        r.u32()?;
    }
    r.expect_zeros(CHAIN_TAIL_ZEROS, "chain zero bytes")?;
    if r.u32()? > 1 {
        return Err(bad(format!("chain flag at +{}", r.p)));
    }
    let list = ids.iter().copied().map(V::from).collect();
    r.sketch_chains.push(crate::carchive::reader::SketchChain {
        end: r.p,
        contour,
        curves: ids,
    });
    Ok(V::List(list))
}

const PROFILE_POINT_LEAD: usize = 32;
/// The most zero bytes between that point's two u32 and its f64 `1`.
const PROFILE_POINT_GAP: usize = 32;

/// The start of a component profile's point at the reader's position, the start of its u32 `1`
/// and the end of its f64 `1`, when the next object follows it.
fn comp_profile_point_end(r: &Reader<'_>) -> Option<(usize, usize, usize)> {
    let lead_end = r.p.checked_add(r.zero_run(r.p, PROFILE_POINT_LEAD))?;
    (r.p..=lead_end).find_map(|at| {
        let words = [at.checked_add(24)?, at.checked_add(32)?]
            .into_iter()
            .find(|&w| {
                r.eq(w, &[1, 0, 0, 0])
                    && (at..w)
                        .step_by(8)
                        .all(|q| r.pf64(q).is_ok_and(f64::is_finite))
            })?;
        let gap = words.checked_add(8)?;
        let gap_end = gap.checked_add(r.zero_run(gap, PROFILE_POINT_GAP))?;
        (gap..=gap_end)
            .find(|&q| r.pf64(q).is_ok_and(|v| v == 1.0) && off(q, 8).is_some_and(|p| objat(r, p)))
            .and_then(|scale| scale.checked_add(8).map(|end| (at, words, end)))
    })
}

const OFFSET_PROFILE_SHORT_TAIL: usize = 8;
const OFFSET_PROFILE_WORDS: usize = 3;
const OFFSET_PROFILE_WORD_MAX: u32 = 2;
const OFFSET_BODIES: u32 = 64;
/// The most zero bytes before an offset profile's count of loop identifiers.
const OFFSET_PROFILE_ZEROS: usize = 64;
/// More loop identifiers than an offset profile can count.
const OFFSET_LOOPS: u32 = 1000;

pub(crate) fn pgmprofile(reader: &mut Reader<'_>) -> Res<V> {
    let nl = reader.u16()?;
    for _ in 0..nl {
        reader.ptr(None)?;
    }
    reader.u16()?;
    let distance = reader.f64()?;
    let run = reader.zero_run(reader.p, OFFSET_PROFILE_ZEROS);
    // Where the loop identifiers end whose count stands behind `zeros` zero bytes.
    let identifiers = |zeros: usize| {
        let at = reader.p.checked_add(zeros)?;
        let count = reader
            .pu32(at)
            .ok()
            .filter(|count| zeros >= 8 && (1..OFFSET_LOOPS).contains(count))?;
        let id_bytes = 4_usize.checked_mul(usize::try_from(count).ok()?)?;
        at.checked_add(4)?.checked_add(id_bytes)
    };
    // The low byte of the count can be zero, so that the count starts inside the run.
    let lists = || {
        [Some(run), run.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter_map(identifiers)
    };
    let bodies = lists().find_map(|end| {
        let count = reader.pu32(end.checked_add(4)?).ok()?;
        let bodies_at = end.checked_add(8)?;
        ((1..=OFFSET_BODIES).contains(&count) && objat(reader, bodies_at))
            .then_some((count, bodies_at))
    });
    if let Some((bodies, bodies_at)) = bodies {
        // The loop identifiers, a u32 and a count of objects in place of the
        // offset values.
        reader.p = bodies_at;
        for _ in 0..bodies {
            reader.ptr(None)?;
        }
        return Ok(V::map([
            ("loops", V::from(nl)),
            ("dist", V::from(distance)),
        ]));
    }
    if reader.zeros(reader.p, OFFSET_PROFILE_SHORT_TAIL + 2)
        && off(reader.p, OFFSET_PROFILE_SHORT_TAIL + 2)
            .is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX))
        && off(reader.p, OFFSET_PROFILE_SHORT_TAIL + 18).is_some_and(|p| objat(reader, p))
    {
        // Eight zero bytes, then the sketch's face words and face reference.
        reader.skip(OFFSET_PROFILE_SHORT_TAIL);
        return Ok(V::map([
            ("loops", V::from(nl)),
            ("dist", V::from(distance)),
        ]));
    }
    let counted = lists()
        .find(|&end| off(end, 4).is_some_and(|p| reader.pu32(p).is_ok_and(|word| word == 0)));
    let Some(identifiers_end) = counted else {
        if !(0..OFFSET_PROFILE_WORDS).all(|i| {
            4_usize
                .checked_mul(i)
                .and_then(|off| reader.p.checked_add(off))
                .is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= OFFSET_PROFILE_WORD_MAX))
        }) {
            return Err(bad(format!("offset profile words at +{}", reader.p)));
        }
        reader.skip(4 * OFFSET_PROFILE_WORDS);
        return Ok(V::map([
            ("loops", V::from(nl)),
            ("dist", V::from(distance)),
        ]));
    };
    reader.p = at_off(identifiers_end, 4, "offset profile end")?;
    reader.expect_zeros(4, "offset profile u32 0")?;
    reader.f64()?;
    for _ in 0..6 {
        reader.f64()?;
    }
    reader.expect_bytes(&[2, 0], "offset profile u16 2")?;
    let nxt = reader.ptr(Some(&["sgPGMProfileData_c"]))?;
    Ok(V::map([
        ("loops", V::from(nl)),
        ("dist", V::from(distance)),
        ("next", V::from(nxt)),
    ]))
}

pub(crate) fn pgmloop(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    r.u32()?;
    let n = r.u16()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::map([("edges", V::from(n))]))
}

const SECTION_HANDLES: u16 = 4096;

/// `sgPGMSectionedOffsetEdgeData_c`: a u32, a u16 count and that many
/// `sgPGMSectionHandles_c` objects.
pub(crate) fn pgmsectioned(r: &mut Reader<'_>) -> Res<V> {
    let edge = r.u32()?;
    super::feature::skip_counted_ptrs(r, SECTION_HANDLES, "sectioned offset edge count")?;
    Ok(V::from(edge))
}

/// `sgPGMSectionHandles_c`: a handle object and u32 `0`.
pub(crate) fn pgmsectionhandles(r: &mut Reader<'_>) -> Res<V> {
    let handle = r.ptr(None)?;
    r.expect_zeros(4, "section handles u32 0")?;
    Ok(V::from(handle))
}

pub(crate) fn pgmedge(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.u32()?))
}

const TEMP_AXIS_VALUES: usize = 7;
/// The zero bytes between a temporary axis's values and its name below `swVersion` 15000.
const TEMP_AXIS_NAME_ZEROS_BEFORE_15000: usize = 7;

/// Whether a temporary axis's values start at `at` in a file below `swVersion` 15000: seven
/// finite f64 whose last three are a unit direction, the zero bytes and the name's `CString`.
fn temp_axis_values_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(values) = (0..TEMP_AXIS_VALUES)
        .map(|i| {
            let off = 8_usize
                .checked_mul(i)
                .and_then(|d| at.checked_add(d))
                .ok_or_else(|| bad("temp axis offset"))?;
            r.pf64(off)
        })
        .collect::<Res<Vec<f64>>>()
    else {
        return false;
    };
    let values = [0, 1, 2, 3, 4, 5, 6].map(|i| values[i]);
    let Some(end) = at.checked_add(8 * TEMP_AXIS_VALUES) else {
        return false;
    };
    values.iter().all(|v| v.is_finite())
        && crate::axis_tail::unit_direction_values([values[4], values[5], values[6]]).is_some()
        && r.zeros(end, TEMP_AXIS_NAME_ZEROS_BEFORE_15000)
        && off(end, TEMP_AXIS_NAME_ZEROS_BEFORE_15000).is_some_and(|p| r.eq(p, &STRING_MARKER))
}

/// The temporary axis's handle-block end: twelve zero bytes, i32 -1 and
/// eight zero bytes, or twenty or sixteen zero bytes.
fn tempaxis_tail(r: &mut Reader<'_>, what: &str) -> Res<()> {
    if off(r.p, 12).is_some_and(|p| r.ffs(p, 4)) {
        r.expect_bytes(&zeros12_then(&[0xff; 4]), what)?;
        r.expect_zeros(8, "temp axis 8 zero")
    } else if before_handle_gap(r)
        && r.zeros(r.p, TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000)
        && off(r.p, TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000).is_some_and(|p| temp_axis_values_at(r, p))
    {
        // Before 9000, eight zero bytes before the axis values.
        r.skip(TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000);
        Ok(())
    } else if r.zeros(r.p, 16) && off(r.p, 16).is_some_and(|p| !r.zeros(p, 8)) && !r.zeros(r.p, 20)
    {
        // Sixteen zero bytes before the axis values.
        r.skip(16);
        Ok(())
    } else {
        r.expect_zeros(20, "temp axis 20 zero")
    }
}

/// The bytes from a component temporary axis's u32 `1` to its -12345 run.
const TEMP_AXIS_RUN_AT: usize = 24;
const TEMP_AXIS_COMPONENT_ZEROS: usize = 20;

/// The length of the two i32 `-12345` handle words of a temporary axis.
const TEMP_AXIS_PAIR_LEN: usize = 8;

/// The `swVersion` whose temporary axis can write [`TEMP_AXIS_COMPONENT_ZEROS`] after its stream
/// address.
const TEMP_AXIS_LONG_ZEROS_VERSION: u32 = 12000;
const TEMP_AXIS_ADDRESS_ZEROS: usize = 16;

/// Those zero bytes in a file whose `swVersion` is below [`HANDLE_GAP_VERSION`].
const TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000: usize = 8;
const TEMP_AXIS_UNNAMED_ZEROS: usize = 64;

/// The bytes from an unnamed temporary axis's values to the next object, where two f64 `0.5`
/// stand among zero bytes.
const TEMP_AXIS_HALVES_BLOCK: usize = 93;
/// The offsets from the end of the axis values at which the two f64 `0.5` can start.
const TEMP_AXIS_HALVES_AT: [usize; 2] = [52, 53];

/// Where the two f64 `0.5` of an unnamed temporary axis start, when the
/// [`TEMP_AXIS_HALVES_BLOCK`] bytes from `values_end` are zero but for those values and the next
/// object follows them.
fn temp_axis_halves_at(r: &Reader<'_>, values_end: usize) -> Option<usize> {
    let end = values_end.checked_add(TEMP_AXIS_HALVES_BLOCK)?;
    TEMP_AXIS_HALVES_AT
        .into_iter()
        .filter_map(|lead| values_end.checked_add(lead))
        .find(|&at| {
            sub(at, values_end).is_some_and(|len| r.zeros(values_end, len))
                && r.pf64(at).is_ok_and(|v| v == 0.5)
                && off(at, 8).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 0.5))
                && off(at, 16).is_some_and(|p| sub(end, p).is_some_and(|len| r.zeros(p, len)))
                && objat(r, end)
        })
}

pub(crate) fn tempaxis(r: &mut Reader<'_>) -> Res<V> {
    let e = r.ptr(None)?;
    if let Some(start) = mate_selection_start(r, r.p).filter(|_| r.st.mate) {
        r.p = at_off(start, 2, "tempaxis mate")?;
        return super::ctx::mateselection(r, "moTempAxisRef_w", e);
    }
    if r.st.mate && r.zeros(r.p, 2) && off(r.p, 2).is_some_and(|p| objat(r, p)) {
        // In a mate's selection list: u16 `0` before the next selection.
        r.skip(2);
        return Ok(V::from(e));
    }
    if r.eq(r.p, &[1, 0, 0, 0, 0, 0, 0, 0])
        && off(r.p, TEMP_AXIS_RUN_AT).is_some_and(|p| r.eq(p, &M12345))
    {
        // A component axis: u32 `1`, u32 `0`, four u32, the -12345 run, u32
        // `0`, the version slot and zero bytes before the axis.
        r.skip(const { TEMP_AXIS_RUN_AT + M12345.len() });
        r.expect_zeros(4, "temp axis u32 0 after the run")?;
        r.u32()?;
        if r.zeros(r.p, 12) && off(r.p, 12).is_some_and(|p| r.ffs(p, 4)) {
            // Twelve zero bytes, i32 `-1` and eight zero bytes.
            tempaxis_tail(r, "temp axis component -1")?;
        } else {
            r.expect_zeros(TEMP_AXIS_COMPONENT_ZEROS, "temp axis component zero bytes")?;
        }
        let z = if ver_or(r, 99999) < 15000 { 7 } else { 59 };
        if !r
            .p
            .checked_add(8 * 7)
            .and_then(|p| p.checked_add(z))
            .is_some_and(|p| r.eq(p, &STRING_MARKER))
        {
            return Ok(V::from(e));
        }
        let ax = f64s(r, TEMP_AXIS_VALUES)?;
        r.expect_zeros(z, &format!("temp axis {z} zero"))?;
        let nm = r.cstring()?;
        return Ok(V::List(vec![V::from(e), ax, V::Str(nm)]));
    }
    if !r.eq(r.p, &[0, 0, 1, 0]) {
        return Ok(V::from(e));
    }
    r.skip(4);
    let cc = r.ptr(None)?;
    if cc.is_obj() {
        tempaxis_tail(r, "temp axis -1")?;
    } else {
        r.expect_zeros(4, "temp axis u32 0")?;
        r.u32()?;
        if r.zeros(r.p, 4)
            && off(r.p, 8).is_some_and(|p| r.zeros(p, 4))
            && off(r.p, 12).is_some_and(|p| r.eq(p, &M12345))
        {
            // An identifier in the middle of the twelve zero bytes.
            r.skip(4);
            r.u32()?;
            r.skip(4);
        } else {
            r.expect_zeros(12, "temp axis zero bytes")?;
        }
        let pair_end = at_off(r.p, TEMP_AXIS_PAIR_LEN + 8, "tempaxis pair end")?;
        let address_zeros = if before_handle_gap(r) {
            TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000
        } else if r.ver == Some(TEMP_AXIS_LONG_ZEROS_VERSION)
            && r.zeros(pair_end, TEMP_AXIS_COMPONENT_ZEROS)
            && off(pair_end, TEMP_AXIS_COMPONENT_ZEROS).is_some_and(|p| temp_axis_values_at(r, p))
        {
            // The axis values stand after twenty zero bytes, as in a component's axis.
            TEMP_AXIS_COMPONENT_ZEROS
        } else {
            TEMP_AXIS_ADDRESS_ZEROS
        };
        if r.eq(r.p, &M12345[..TEMP_AXIS_PAIR_LEN])
            && off(r.p, TEMP_AXIS_PAIR_LEN).is_some_and(|p| r.zeros(p, 4))
            && r.zeros(pair_end, address_zeros)
        {
            // Two handle words, a zero u32, a stream address and zero bytes
            // stand where the three-word form has its block.
            r.skip(TEMP_AXIS_PAIR_LEN + 4);
            r.u32()?;
            r.expect_zeros(address_zeros, "temp axis address zero")?;
        } else {
            if r.eq(r.p, &M12345)
                || (off(r.p, 12).is_some_and(|p| r.zeros(p, 4))
                    && off(r.p, 16).is_some_and(|p| isver(r, p)))
            {
                r.skip(12);
            } else {
                r.expect_bytes(&M12345[..8], "temp axis -12345")?;
            }
            r.expect_zeros(4, "")?;
            if isver(r, r.p)
                || (off(r.p, 4).is_some_and(|p| r.zeros(p, 12))
                    && off(r.p, 16).is_some_and(|p| r.ffs(p, 4)))
            {
                // The version word, or four bytes before twelve zero bytes and four `ff` bytes.
                r.skip(4);
            }
            tempaxis_tail(r, "temp axis -1 b")?;
        }
    }
    let z = if ver_or(r, 99999) < 15000 { 7 } else { 59 };
    let values_end = at_off(r.p, 8 * 7, "tempaxis values end")?;
    if !off(values_end, z).is_some_and(|p| r.eq(p, &STRING_MARKER)) {
        if temp_axis_halves_at(r, values_end).is_some() {
            // No name: zero bytes with two f64 `0.5` among them, then the next object.
            let ax = f64s(r, 7)?;
            r.p = at_off(values_end, TEMP_AXIS_HALVES_BLOCK, "tempaxis halves end")?;
            return Ok(V::List(vec![V::from(e), ax]));
        }
        if let Some(run) = (0..=TEMP_AXIS_UNNAMED_ZEROS).find(|&run| {
            r.zeros(values_end, run) && off(values_end, run).is_some_and(|p| objat(r, p))
        }) {
            // No name: zero bytes, then the next object.
            let ax = f64s(r, 7)?;
            r.skip(run);
            return Ok(V::List(vec![V::from(e), ax]));
        }
    }
    let ax = f64s(r, 7)?;
    r.expect_zeros(z, &format!("temp axis {z} zero"))?;
    let nm = r.cstring()?;
    Ok(V::List(vec![V::from(e), ax, V::Str(nm)]))
}

pub(crate) fn extline(r: &mut Reader<'_>) -> Res<V> {
    let p = r.ptr(None)?;
    let w = r.u16()?;
    Ok(V::List(vec![V::from(p), V::from(w)]))
}

pub(crate) fn onecontour(r: &mut Reader<'_>) -> Res<V> {
    let n = u32::from(r.u16()?);
    let at = r.object_start();
    let mut out = r.list_storage(n, 2, "read SLDPRT archive object list")?;
    let mut curves = Vec::new();
    for item in &mut out {
        let [from, _] = r.hop_marks();
        *item = V::from(r.ptr(None)?);
        curves.extend(r.contour_curve(from));
    }
    let contour = crate::carchive::reader::WalkedContour { at, curves };
    r.region_contours.push(contour);
    Ok(V::List(out))
}

/// *g* contour groups: each a `moOneContour_c`, a u16 count and that many
/// box objects, a u16 and the u32 group identifier; returns the identifiers.
fn contour_groups(reader: &mut Reader<'_>, groups: u16) -> Res<Vec<u32>> {
    let mut ids = Vec::new();
    for _ in 0..groups {
        reader.ptr(Some(&["moOneContour_c"]))?;
        reader.st.core.skbox = true;
        let res = (|| -> Res<()> {
            let count_ = reader.u16()?;
            for _ in 0..count_ {
                reader.ptr(None)?;
            }
            Ok(())
        })();
        reader.st.core.skbox = false;
        res?;
        reader.u16()?;
        ids.push(reader.u32()?);
    }
    Ok(ids)
}

const CHOOSER_CHAINS: u16 = 64;
/// The bytes of the u32 and u16 pair after those chains.
const CHOOSER_PAIR: usize = 6;
const CHOOSER_CHAIN_REACH: usize = 1024;

/// Whether a contour group block starts at `at`: u32 `100000` + *g*, u16
/// *g* and a `moOneContour_c`.
fn contour_groups_at(r: &Reader<'_>, at: usize) -> bool {
    contour_group_at(r, at).is_some_and(|groups| {
        off(at, 4).is_some_and(|p| r.pu16(p).is_ok_and(|g| u32::from(g) == groups))
            && (groups == 0
                || off(at, 6).is_some_and(|p| isclass(r, p, &["moOneContour_c"]).unwrap_or(false)))
    })
}

/// The largest u32 that can stand in place of a chooser's two hop lists.
const CHOOSER_WORD_MAX: u32 = 64;
/// How far a handle block's i32 `-12345` run can stand after that u32.
const CHOOSER_WORD_HANDLE_REACH: usize = 40;

fn chooser_word_one_at(r: &Reader<'_>) -> bool {
    r.pu32(r.p)
        .is_ok_and(|w| (1..=CHOOSER_WORD_MAX).contains(&w))
        && off(r.p, 4).is_some_and(|p| objat(r, p))
}

/// Whether a small u32 (at least `2`) stands at the reader's position in place of a chooser's two
/// hop lists, with a handle block's i32 `-12345` run after it and no object between them.
fn chooser_word_before_handle_block_at(r: &Reader<'_>) -> bool {
    let Some(start) = r.p.checked_add(4) else {
        return false;
    };
    let Some(reach) = start.checked_add(CHOOSER_WORD_HANDLE_REACH) else {
        return false;
    };
    r.pu32(r.p)
        .is_ok_and(|w| (2..=CHOOSER_WORD_MAX).contains(&w))
        && r.find(&M12345, start, reach)
            .is_some_and(|run| !(start..run).any(|q| objat(r, q)))
}

fn hops2(r: &mut Reader<'_>) -> Res<(u16, u16)> {
    let n = r.u16()?;
    for _ in 0..n {
        hop(r)?;
    }
    let m = r.u16()?;
    for _ in 0..m {
        hop(r)?;
    }
    Ok((n, m))
}

fn hop(r: &mut Reader<'_>) -> Res<()> {
    if !objat(r, r.p)
        && contour_group_at(r, r.p).is_some()
        && off(r.p, 4).is_some_and(|p| objat(r, p))
    {
        r.skip(4);
    }
    r.ptr(None)?;
    Ok(())
}

fn triple(bid: u32, n: u16, m: u16) -> V {
    V::List(vec![V::from(bid), V::from(n), V::from(m)])
}

/// A chooser box with no chains: a little-endian u16 and one handle object or a null pointer
/// before its group identifier.
fn chooser_handle(r: &mut Reader<'_>) -> Res<()> {
    let wide_handle = at_off(r.p, CHOOSER_PAIR, "chooser wide handle")?;
    if r.pu32(r.p)? <= u32::from(CHOOSER_CHAINS)
        && r.pu16(at_off(r.p, 4, "chooser handle")?)? <= CONTOUR_HOP_LIMIT
        && known_handle_at(r, wide_handle)
        && handle_end(r, wide_handle).is_some_and(|end| contour_groups_at(r, end))
    {
        // A u32 and a u16 before the handle and the contour group block.
        r.skip(CHOOSER_PAIR);
        r.ptr(None)?;
        return Ok(());
    }
    let handle_at = at_off(r.p, 2, "chooser handle at")?;
    if r.pu16(r.p)? <= CONTOUR_HOP_LIMIT
        && r.zeros(handle_at, 2)
        && off(handle_at, 2).is_some_and(|p| contour_group_at(r, p).is_some())
    {
        // The u16 and a null handle before the group identifier.
        r.skip(4);
        return Ok(());
    }
    if r.pu16(r.p)? <= CONTOUR_HOP_LIMIT
        && known_handle_at(r, handle_at)
        && handle_end(r, handle_at).is_some_and(|end| contour_group_at(r, end).is_some())
    {
        r.u16()?;
        r.ptr(None)?;
    }
    Ok(())
}

/// Skips the u32 a contour chooser can write before its hop lists: with or without u32 `0` before
/// two empty lists and the next object, before an empty list and a list of one null hop, or before
/// a list of hops.
fn skip_chooser_tail_word(r: &mut Reader<'_>) {
    if !r
        .pu32(r.p)
        .is_ok_and(|w| w != 0 && w <= u32::from(CHOOSER_CHAINS))
    {
        return;
    }
    let Some(p4) = r.p.checked_add(4) else {
        return;
    };
    if r.zeros(p4, 8) && off(r.p, 12).is_some_and(|p| objat(r, p)) {
        r.skip(8);
    } else if (r.zeros(p4, 4) && off(r.p, 8).is_some_and(|p| objat(r, p)))
        || r.eq(p4, &[0, 0, 1, 0, 0, 0])
        || (r
            .pu16(p4)
            .is_ok_and(|n| (1..=CONTOUR_HOP_LIMIT).contains(&n))
            && off(r.p, 6).is_some_and(|p| objat(r, p)))
    {
        r.skip(4);
    }
}

fn known_handle_at(r: &Reader<'_>, at: usize) -> bool {
    r.tagged_class_at(at).is_some_and(|c| c.ends_with("Handle"))
}

/// Skips the u32 group identifier (`100000` + *G*) that a contour chooser
/// can write before its hop lists, alone or after a u32, when a hop list
/// follows it.
fn skip_chooser_group_id(r: &mut Reader<'_>) -> Res<()> {
    if hops_at(r, r.p)? {
        return Ok(());
    }
    for lead in [4_usize, 8] {
        if let Some(at) = r.p.checked_add(lead) {
            if off(at, 2).is_some_and(|end| end <= r.len())
                && sub(at, 4).is_some_and(|p| contour_group_at(r, p).is_some())
                && hops_at(r, at)?
            {
                r.skip(lead);
                return Ok(());
            }
        }
    }
    Ok(())
}

fn hops_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if at.checked_add(4).is_none_or(|end| end > r.len()) {
        return Ok(false);
    }
    let n = r.pu16(at)?;
    Ok(n <= CONTOUR_HOP_LIMIT && (n == 0 || off(at, 2).is_some_and(|p| objat(r, p))))
}

const CONTOUR_HOP_LIMIT: u16 = 64;

fn contours_boxed(r: &mut Reader<'_>, g: u16, cs: &mut usize) -> Res<V> {
    for i in 0..g {
        if i != 0 {
            r.ptr(Some(&["moOneContour_c"]))?;
            *cs = at_off(*cs, 1, "contour count overflow")?;
        }
        let nb = r.u16()?;
        for _ in 0..nb {
            r.ptr(Some(&["moBBoxCenterData_c"]))?;
        }
    }
    r.u32()?;
    let bid = super::feature::short_or_long_ref(r)?;
    r.u32()?;
    r.u32()?;
    r.u16()?;
    if isclass(r, r.p, &["suObArray"])? {
        r.ptr(None)?;
        skip_ob_arrays(r)?;
        if off(r.p, 2).is_some_and(|p| r.pu16(p).ok() == Some(0) && !objat(r, p))
            && off(r.p, 4).is_some_and(|p| {
                r.pu16(p)
                    .is_ok_and(|n| (1..=CONTOUR_HOP_LIMIT).contains(&n))
            })
            && off(r.p, 6).is_some_and(|p| objat(r, p))
        {
            r.skip(4);
        }
    } else {
        r.u16()?;
        r.u16()?;
        chooser_handle(r)?;
    }
    if !contour_groups_at(r, r.p) {
        chooser_handle(r)?;
    }
    let chains = r.pu16(r.p)?;
    let bare = (1..=CHOOSER_CHAINS).contains(&chains)
        && off(r.p, 2).is_some_and(|p| isclass(r, p, &["moSketchChain_c"]).unwrap_or(false));
    let reach = at_off(r.p, CHOOSER_CHAIN_REACH, "chooser chain reach")?;
    let pair_at = (r.p..reach).find(|&q| {
        let Some(handle) = q.checked_add(CHOOSER_PAIR) else {
            return false;
        };
        r.pu32(q)
            .is_ok_and(|word| word <= u32::from(CHOOSER_CHAINS))
            && off(q, 4).is_some_and(|p| r.pu16(p).is_ok_and(|w| Ok(u32::from(w)) == r.pu32(q)))
            && known_handle_at(r, handle)
            && handle_end(r, handle).is_some_and(|end| contour_groups_at(r, end))
    });
    if let Some(pair_at) =
        pair_at.filter(|_| bare || isclass(r, r.p, &["suObArray"]).unwrap_or(false))
    {
        // A chain array (or bare chains), a u32 and u16 pair, a handle and the
        // contour group block.
        if bare {
            r.skip(2);
            for _ in 0..chains {
                r.ptr(Some(&["moSketchChain_c"]))?;
            }
        } else {
            r.ptr(Some(&["suObArray"]))?;
        }
        if r.p != pair_at {
            return Err(bad(format!("chooser chains end at +{}", r.p)));
        }
        r.skip(CHOOSER_PAIR);
        r.ptr(None)?;
    }
    if let Some(lead) = [0_usize, 4, 8]
        .into_iter()
        .find(|&lead| off(r.p, lead).is_some_and(|p| contour_groups_at(r, p)))
    {
        r.skip(lead);
        r.u32()?;
        let groups = r.u16()?;
        contour_groups(r, groups)?;
        return Ok(V::List(vec![
            V::Int(i64::try_from(*cs).map_err(|_| bad("contour count exceeds i64"))?),
            V::List(vec![triple(bid, groups, 0)]),
        ]));
    }
    skip_chooser_group_id(r)?;
    let (n, m) = hops2(r)?;
    Ok(V::List(vec![
        V::Int(i64::try_from(*cs).map_err(|_| bad("contour count exceeds i64"))?),
        V::List(vec![triple(bid, n, m)]),
    ]))
}

fn skip_ob_arrays(r: &mut Reader<'_>) -> Res<()> {
    while isclass(r, r.p, &["suObArray"])?
        || (r.zeros(r.p, 2)
            && off(r.p, 2).is_some_and(|p| isclass(r, p, &["suObArray"]).unwrap_or(false)))
    {
        // A further array of chains, after an optional u16 `0`.
        if !objat(r, r.p) {
            r.skip(2);
        }
        r.ptr(Some(&["suObArray"]))?;
    }
    Ok(())
}

fn contour_boxes(r: &mut Reader<'_>, g: u16, cs: usize) -> Res<V> {
    let nb = r.u16()?;
    let mut out = Vec::new();
    for _ in 0..nb {
        let bx = r.ptr(Some(&["moBBoxCenterData_c"]))?;
        if !bx.is_null() || g != 0 {
            r.u32()?;
        }
        let bid = super::feature::short_or_long_ref(r)?;
        r.u32()?;
        r.u32()?;
        r.u16()?;
        if isclass(r, r.p, &["suObArray"])? {
            r.ptr(None)?;
            skip_ob_arrays(r)?;
            chooser_handle(r)?;
        } else {
            r.u16()?;
            r.u16()?;
            chooser_handle(r)?;
        }
        if let Some(z) = CONTOUR_GROUP_LEADS
            .into_iter()
            .find(|&z| r.zeros(r.p, z) && off(r.p, z).is_some_and(|p| contour_groups_at(r, p)))
        {
            // The contour group block, after zero, four or eight zero bytes.
            r.skip(z);
            r.u32()?;
            let groups = r.u16()?;
            contour_groups(r, groups)?;
            out.push(triple(bid, groups, 0));
            continue;
        }
        skip_chooser_group_id(r)?;
        skip_chooser_tail_word(r);
        let (n, m) = hops2(r)?;
        out.push(triple(bid, n, m));
    }
    Ok(V::List(vec![
        V::Int(i64::try_from(cs).map_err(|_| bad("contour count exceeds i64"))?),
        V::List(out),
    ]))
}

const CONTOUR_GROUP_LEADS: [usize; 3] = [0, 4, 8];

/// The bytes of a contour chooser's word head before its `suObArray`: u32 `0`,
/// two u32 and a u16.
const CHOOSER_WORD_HEAD: usize = 14;

pub(crate) fn contourchooser(r: &mut Reader<'_>) -> Res<V> {
    let g = r.u16()?;
    if g == 0
        && r.eq(r.p, &[1, 0, 0, 0])
        && off(r.p, 16).is_some_and(|p| isclass(r, p, &["suObArray"]).unwrap_or(false))
    {
        r.skip(4);
        let bid = super::feature::short_or_long_ref(r)?;
        r.u32()?;
        r.u32()?;
        r.u16()?;
        r.ptr(Some(&["suObArray"]))?;
        skip_ob_arrays(r)?;
        if off(r.p, 2).is_some_and(|p| r.pu16(p).ok() == Some(0) && !objat(r, p))
            && off(r.p, 4).is_some_and(|p| {
                r.pu16(p)
                    .is_ok_and(|n| (1..=CONTOUR_HOP_LIMIT).contains(&n))
            })
            && off(r.p, 6).is_some_and(|p| objat(r, p))
        {
            r.skip(4);
        }
        chooser_handle(r)?;
        skip_chooser_group_id(r)?;
        skip_chooser_tail_word(r);
        let (n, m) = hops2(r)?;
        return Ok(V::List(vec![V::Int(0), V::List(vec![triple(bid, n, m)])]));
    }
    if g == 0
        && r.zeros(r.p, 4)
        && off(r.p, CHOOSER_WORD_HEAD)
            .is_some_and(|p| isclass(r, p, &["suObArray"]).unwrap_or(false))
    {
        r.skip(4);
        let count = r.u32()?;
        let bid = r.u32()?;
        r.u16()?;
        r.ptr(Some(&["suObArray"]))?;
        while isclass(r, r.p, &["suObArray"])? {
            r.ptr(Some(&["suObArray"]))?;
        }
        skip_chooser_tail_word(r);
        if chooser_word_one_at(r) || chooser_word_before_handle_block_at(r) {
            // A small u32 in place of the hop lists, then the next object or a handle block.
            let word = r.u32()?;
            return Ok(V::List(vec![
                V::Int(0),
                V::from(count),
                V::List(vec![triple(bid, 0, 0)]),
                V::from(word),
            ]));
        }
        let (n, m) = hops2(r)?;
        return Ok(V::List(vec![
            V::Int(0),
            V::from(count),
            V::List(vec![triple(bid, n, m)]),
        ]));
    }
    let mut cs = usize::from(g != 0);
    if g != 0 {
        r.ptr(None)?;
    }
    if g > 1 && off(r.p, 2).is_some_and(|p| isclass(r, p, &["moBBoxCenterData_c"]).unwrap_or(false))
    {
        r.st.core.skbox = true;
        let res = contours_boxed(r, g, &mut cs);
        r.st.core.skbox = false;
        return res;
    }
    for _ in 1..g {
        r.ptr(None)?;
        cs = at_off(cs, 1, "contour count overflow")?;
    }
    r.st.core.skbox = true;
    let res = contour_boxes(r, g, cs);
    r.st.core.skbox = false;
    res
}

const SLOT_BLOCKS: [usize; 2] = [72, 64];

pub(crate) fn slot(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    let sid = r.u32()?;
    let blk = r.p;
    r.slots.push(blk);
    let len = SLOT_BLOCKS
        .into_iter()
        .find(|&len| off(blk, len).is_some_and(|p| r.tagged_class_at(p).is_some()))
        .unwrap_or(SLOT_BLOCKS[0]);
    r.skip(len);
    let mut hs = Vec::new();
    for _ in 0..6 {
        hs.push(V::from(r.ptr(None)?));
    }
    // The little-endian u32 at byte 17 of the 72-byte block.
    let kind = r.pu32(at_off(blk, 17, "slot kind")?)?;
    Ok(V::map([
        ("id", V::from(sid)),
        ("kind", V::from(kind)),
        ("handles", V::List(hs)),
    ]))
}

/// `sgSlotHandle` (`slothandle`): a handle's ten bytes in any form `handle` reads, then a
/// cell whose selector can open a further `sgSlotHandle` written in place; that object's
/// body is the cell's remaining ten bytes.
pub(crate) fn slothandle(r: &mut Reader<'_>) -> Res<V> {
    let slot = handle(r)?;
    let sel = r.pu16(r.p)?;
    let nested = r
        .tagged_class_at(r.p)
        .filter(|class| &***class == "sgSlotHandle")
        .cloned();
    r.p = r.tag_end(r.p);
    if let Some(class) = nested {
        r.objs.insert(r.counter, class);
        r.bump_counter()?;
    }
    if r.st.mate && mate_selection_start(r, r.p) == Some(r.p) {
        // In a mate the selection follows; its u16 `0` stands in place of the index.
        return Ok(V::List(vec![slot, V::from(sel)]));
    }
    let idx = r.u16()?;
    r.expect_bytes(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0], "slot handle cell")?;
    Ok(V::List(vec![slot, V::from(sel), V::from(idx)]))
}

const COMP_PROFILE_VALUE_REACH: usize = 64;
const COMP_PROFILE_BOX_HEAD: [u8; 11] = [0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0];
/// The largest of the four u32 after that block's f64.
const COMP_PROFILE_WORD_MAX: u32 = 255;

const COMP_PROFILE_ID_VALUES_REACH: usize = 128;

/// Where the next object stands when a component profile's handle block ends at `at` with twelve
/// zero bytes, i32 `-1` and a u32 identifier: right after the identifier, or after values that
/// open with a normal f64 (not a denormal, as words such as i32 `-7` and u32 `0` read) and hold
/// no object.
fn comp_profile_id_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let id = at.checked_add(COMP_PROFILE_ID_LEAD + 4)?;
    if !r.zeros(at, COMP_PROFILE_ID_LEAD)
        || !off(at, COMP_PROFILE_ID_LEAD).is_some_and(|p| r.ffs(p, 4))
        || objat(r, id)
    {
        return None;
    }
    let values = id.checked_add(4)?;
    if objat(r, values) {
        return Some(values);
    }
    let start = values.checked_add(8)?;
    let reach = values.checked_add(COMP_PROFILE_ID_VALUES_REACH)?;
    r.pf64(values)
        .is_ok_and(f64::is_normal)
        .then(|| (start..reach).find(|&q| objat(r, q)))
        .flatten()
}

const OWNER_HEAD_ZEROS: [usize; 8] = [0, 2, 4, 8, 10, 12, 14, 16];
const OWNER_BLOCK_FIXED: usize = 35;

/// Whether an owner feature's block head stands at `at`: u32 `1` and four zero bytes, or zero
/// bytes, and then the block's fixed bytes and its tail record.
fn owner_head_at(r: &Reader<'_>, at: usize) -> bool {
    if r.eq(at, &[1, 0, 0, 0]) && off(at, 4).is_some_and(|p| r.zeros(p, 4)) {
        return true;
    }
    for z in OWNER_HEAD_ZEROS {
        if r.zeros(at, z)
            && at
                .checked_add(z)
                .and_then(|p| p.checked_add(OWNER_BLOCK_FIXED))
                .is_some_and(|p| super::feature::tailat(r, p).is_some())
        {
            return true;
        }
    }
    false
}

const COMP_PROFILE_ID_LEAD: usize = 12;
const COMP_PROFILE_ID_TAIL: usize = 32;
/// Offset of the eight `ff` bytes after a component profile value block:
/// twelve zero bytes, i32 `-1`, an f64 and nine zero bytes.
const COMP_PROFILE_VALUED_TAIL: usize = 33;
const COMP_PROFILE_TAIL_GAP: usize = 64;
const COMP_PROFILE_HANDLE_REACH: usize = 40;

/// The words after a comp profile's chooser count: -1 and u32 `0`.
const COMP_PROFILE_CHOOSER_HEAD: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
const COMP_PROFILE_CHOOSER_LIMIT: u32 = 64;
const COMP_PROFILE_CHOOSER_REACH: usize = 96;

/// Where a profile's f64 value stands when zero and `ff` bytes, the value, four small u32 and f64
/// `1` reach the next object.
fn valued_profile_end(r: &Reader<'_>) -> Option<usize> {
    let reach = r.p.checked_add(COMP_PROFILE_VALUE_REACH)?;
    (r.p..reach).find(|&q| {
        sub(q, r.p).is_some_and(|len| {
            r.slice(r.p, len)
                .iter()
                .all(|&byte| byte == 0 || byte == 0xff)
        }) && (0..4).all(|i| {
            q.checked_add(8)
                .and_then(|p| 4_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= COMP_PROFILE_WORD_MAX))
        }) && off(q, 8).is_some_and(|p| !r.zeros(p, 16))
            && off(q, 24).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
            && off(q, 32).is_some_and(|p| objat(r, p))
    })
}

/// The bytes before a profile point form's point: eight zero bytes, or twelve zero bytes and
/// i32 `-1`.
fn point_profile_lead(r: &Reader<'_>) -> usize {
    if r.zeros(r.p, 12) && off(r.p, 12).is_some_and(|p| r.ffs(p, 4)) {
        COMP_PROFILE_POINT_MINUS_ONE_LEAD
    } else {
        COMP_PROFILE_POINT_LEAD
    }
}

/// The bytes before a point form's point when it writes i32 `-1`.
const COMP_PROFILE_POINT_MINUS_ONE_LEAD: usize = 16;

/// Where a profile's point form ends after its handle block version: eight
/// zero bytes (or twelve and i32 `-1`), a point, eight zero bytes, two u32, zero bytes and f64 `1`
/// before the next object.
fn point_profile_end(r: &Reader<'_>) -> Option<usize> {
    let lead = point_profile_lead(r);
    let point_at = r.p.checked_add(lead)?;
    if !(r.zeros(r.p, lead.min(12))
        && (0..3).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| point_at.checked_add(d))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && !r.zeros(point_at, POINT_BYTES))
    {
        return None;
    }
    let words_at = point_at.checked_add(POINT_BYTES + COMP_PROFILE_POINT_GAP)?;
    let start = words_at.checked_add(8)?;
    let reach = words_at.checked_add(COMP_PROFILE_VALUE_REACH)?;
    (start..reach)
        .find(|&q| {
            sub(q, start).is_some_and(|len| r.zeros(start, len))
                && r.pf64(q).is_ok_and(|v| v == 1.0)
                && off(q, 8).is_some_and(|p| objat(r, p))
        })
        .and_then(|q| q.checked_add(8))
}

const VALUED_HANDLE_VALUES_AT: usize = 22;
const VALUED_HANDLE_VALUES: usize = 10;

/// Where a profile's valued handle form ends when it stands at `at`, after its handle block
/// version: eight zero bytes, a u32, u32 `1`, i32 `-1`, u16 `0`, ten f64, u32 `0` and a tail (none,
/// a u16, a u32 or two u32) before the next object.
fn valued_handle_profile_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let values_end = at.checked_add(VALUED_HANDLE_VALUES_AT + 8 * VALUED_HANDLE_VALUES)?;
    (r.zeros(at, COMP_PROFILE_POINT_LEAD)
        && off(at, 12).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
        && off(at, 16).is_some_and(|p| r.ffs(p, 4))
        && off(at, 20).is_some_and(|p| r.zeros(p, 2))
        && (0..VALUED_HANDLE_VALUES).all(|i| {
            at.checked_add(VALUED_HANDLE_VALUES_AT)
                .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        })
        && r.zeros(values_end, 4))
    .then(|| {
        [0_usize, 2, 4, 8]
            .into_iter()
            .filter_map(|n| values_end.checked_add(4)?.checked_add(n))
            .find(|&end| objat(r, end))
    })
    .flatten()
}

/// Reads a profile's handle block at `run` up to its version.
fn profile_handle(r: &mut Reader<'_>, run: usize) -> Res<()> {
    r.p = run;
    while r.eq(r.p, &M12345[..4]) {
        r.p = at_off(r.p, 4, "profile handle")?;
    }
    r.expect_zeros(4, "comp profile u32 0")?;
    r.u32()?;
    Ok(())
}

/// Reads a profile's ending with a value (an f64, four small u32 and f64 `1` before the next
/// object) into `profile`.
fn valued_profile(r: &mut Reader<'_>, profile: &mut V) -> Res<bool> {
    let Some(at) = valued_profile_end(r) else {
        return Ok(false);
    };
    profile.set("value", V::from(r.pf64(at)?));
    r.p = at_off(at, 32, "valued profile end")?;
    Ok(true)
}

/// Reads a profile's ending with a point into `profile`: the point and two u32, or zero bytes,
/// three or four f64 (a point and a value), u32 `1`, a u32, zero bytes and f64 `1` before the next
/// object.
fn pointed_profile(r: &mut Reader<'_>, profile: &mut V) -> Res<bool> {
    if let Some(end) = point_profile_end(r) {
        r.p =
            r.p.checked_add(point_profile_lead(r))
                .ok_or_else(|| bad("pointed profile lead"))?;
        profile.set("point", f64s(r, 3)?);
        r.skip(COMP_PROFILE_POINT_GAP);
        let words = vec![V::from(r.u32()?), V::from(r.u32()?)];
        profile.set("words", V::List(words));
        r.p = end;
    } else if let Some((point_at, words, end)) = comp_profile_point_end(r) {
        r.p = point_at;
        let point_bytes = sub_at(words, point_at, "pointed profile len")?;
        profile.set("point", f64s(r, point_bytes / 8)?);
        r.p = at_off(words, 4, "pointed profile word")?;
        profile.set("word", V::from(r.u32()?));
        r.p = end;
    } else {
        return Ok(false);
    }
    Ok(true)
}

pub(crate) fn compprofile(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    // A component named inline can still write its feature number, time
    // stamp and handle block.
    if r.st.mate
        && component
            .value()
            .is_some_and(|value| value.get("instance").as_str().is_some())
    {
        if let Some(start) = r.p.checked_add(8) {
            if let Some(reach) = r.p.checked_add(COMP_PROFILE_HANDLE_REACH) {
                if r.find(&M12345[..8], start, reach).is_none() {
                    return Ok(V::map([("component", V::from(component))]));
                }
            }
        }
    }
    let mut faceted = Ptr::Null;
    if isclass(r, r.p, &["moFacetedData_c"])? {
        faceted = r.ptr(Some(&["moFacetedData_c"]))?;
        if r.p >= r.len() || objat(r, r.p) {
            return Ok(V::map([("faceted", V::from(faceted))]));
        }
    }
    let fid = r.u32()?;
    r.u32()?;
    let reach = at_off(r.p, 40, "comp profile reach")?;
    let Some(run) = r.find(&M12345[..8], r.p, reach) else {
        return Err(bad("comp profile -12345"));
    };
    profile_handle(r, run)?;
    let mut ending = V::map([("fid", V::from(fid))]);
    if let Some(handle_point) =
        r.p.checked_add(COMP_PROFILE_HANDLE_POINT)
            .filter(|handle_point| {
                r.zeros(r.p, 12)
                    && off(r.p, 12).is_some_and(|p| r.ffs(p, 4))
                    && off(r.p, 20).is_some_and(|p| r.zeros(p, 2))
                    && (0..3).all(|i| {
                        8_usize
                            .checked_mul(i)
                            .and_then(|off| handle_point.checked_add(off))
                            .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
                    })
            })
    {
        let after = at_off(handle_point, POINT_BYTES, "comp profile point end")?;
        if let Some(next) = object_after_zeros(r, after, COMP_PROFILE_VALUE_REACH) {
            // Twelve zero bytes, i32 `-1`, a u32, u16 `0`, the point and zero
            // bytes up to the next object.
            r.skip(16);
            let id = r.u32()?;
            r.skip(2);
            let point = f64s(r, 3)?;
            r.p = next;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("id", V::from(id)),
                ("point", point),
            ]));
        }
    }
    if pointed_profile(r, &mut ending)? {
        return Ok(ending);
    }
    if r.zeros(r.p, COMP_PROFILE_POINT_LEAD)
        && off(r.p, COMP_PROFILE_POINT_LEAD).is_some_and(|p| !r.zeros(p, 4))
        && off(r.p, COMP_PROFILE_POINT_LEAD + 4).is_some_and(|p| objat(r, p))
    {
        // Eight zero bytes and a u32 before the next object.
        r.skip(COMP_PROFILE_POINT_LEAD);
        let id = r.u32()?;
        return Ok(V::map([("fid", V::from(fid)), ("id", V::from(id))]));
    }
    if let Some(end) = valued_handle_profile_end(r, r.p) {
        // Eight zero bytes, a u32, u32 `1`, i32 `-1`, u16 `0`, ten f64, u32 `0` and a tail.
        r.skip(COMP_PROFILE_POINT_LEAD);
        let id = r.u32()?;
        r.skip(VALUED_HANDLE_VALUES_AT - COMP_PROFILE_POINT_LEAD - 4);
        let values = f64s(r, VALUED_HANDLE_VALUES)?;
        r.skip(4);
        let tail_len = sub_at(end, r.p, "valued handle tail")?;
        let tail = r.slice(r.p, tail_len).to_vec();
        r.p = end;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("id", V::from(id)),
            ("values", values),
            ("tail", V::Bytes(tail)),
        ]));
    }
    if r.zeros(r.p, COMP_PROFILE_ID_LEAD)
        && off(r.p, COMP_PROFILE_ID_LEAD).is_some_and(|p| r.ffs(p, 4))
        && off(r.p, COMP_PROFILE_ID_LEAD + 12).is_some_and(|p| r.zeros(p, 4))
        && off(r.p, COMP_PROFILE_ID_TAIL).is_some_and(|p| r.zeros(p, COMP_PROFILE_ID_LEAD))
        && off(r.p, COMP_PROFILE_ID_TAIL + COMP_PROFILE_ID_LEAD).is_some_and(|p| {
            super::feature::word_lead_at(r, p) || super::feature::objat(r, p) || owner_head_at(r, p)
        })
    {
        // Twelve zero bytes, i32 `-1`, an identifier, a u32, u32 `0`, a u32 and twelve zero bytes
        // before the owner's block tail or the next object.
        r.skip(COMP_PROFILE_ID_LEAD + 4);
        let id = r.u32()?;
        let kind = r.u32()?;
        r.skip(4);
        let value = r.u32()?;
        r.skip(COMP_PROFILE_ID_LEAD);
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("id", V::from(id)),
            ("words", V::List(vec![V::from(kind), V::from(value)])),
        ]));
    }
    if let Some(next) = comp_profile_id_end(r, r.p) {
        // Twelve zero bytes, i32 `-1` and a u32 identifier, then values up to the next object.
        r.skip(COMP_PROFILE_ID_LEAD + 4);
        let id = r.u32()?;
        r.p = next;
        return Ok(V::map([("fid", V::from(fid)), ("id", V::from(id))]));
    }
    let mut tail = vec![0xff; 8];
    tail.extend_from_slice(&[0; 6]);
    let value_reach = at_off(r.p, COMP_PROFILE_VALUE_REACH, "comp profile value reach")?;
    let marked = r
        .find(&1.0_f64.to_le_bytes(), r.p, reach)
        .filter(|&at| {
            sub(at, r.p).is_some_and(|len| {
                r.slice(r.p, len)
                    .iter()
                    .all(|&byte| byte == 0 || byte == 0xff)
            }) && off(at, 8).is_some_and(|p| r.byte(p).is_ok_and(|flag| flag <= 1))
        })
        .or_else(|| {
            // A u32 `1` can stand in the run before the f64 `1`.
            r.find(&1.0_f64.to_le_bytes(), r.p, value_reach)
                .filter(|&at| {
                    sub(at, r.p).is_some_and(|len| {
                        r.slice(r.p, len)
                            .iter()
                            .all(|&byte| matches!(byte, 0 | 1 | 0xff))
                    }) && off(at, 8).is_some_and(|p| r.byte(p).is_ok_and(|flag| flag <= 1))
                })
        })
        .or_else(|| {
            // Zero bytes, an f64 and u32 `1`, then zero bytes up to the f64
            // `1`.
            let at = r.find(&1.0_f64.to_le_bytes(), r.p, value_reach)?;
            (r.p..at.checked_sub(12)?)
                .find(|&q| {
                    sub(q, r.p).is_some_and(|len| r.zeros(r.p, len))
                        && off(q, 8).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
                        && off(q, 12).is_some_and(|p| sub(at, p).is_some_and(|len| r.zeros(p, len)))
                })
                .filter(|_| off(at, 8).is_some_and(|p| r.byte(p).is_ok_and(|flag| flag <= 1)))
                .map(|_| at)
        });
    if marked.is_none() && valued_profile(r, &mut ending)? {
        ending.set("faceted", V::from(faceted));
        return Ok(ending);
    }
    let Some(marker) = marked else {
        let Some(tail_at) = r.find(
            &tail,
            r.p,
            at_off(r.p, COMP_PROFILE_TAIL_GAP, "comp profile tail gap overflow")?,
        ) else {
            return Err(bad(format!("comp profile f64 1 at +{}", r.p)));
        };
        let valued = off(r.p, COMP_PROFILE_VALUED_TAIL).is_some_and(|end| tail_at == end)
            && r.zeros(r.p, 12)
            && off(r.p, 12).is_some_and(|p| r.ffs(p, 4))
            && off(r.p, 24).is_some_and(|p| r.zeros(p, COMP_PROFILE_VALUED_TAIL - 24));
        let tail_len = sub_at(tail_at, r.p, "comp profile tail offset")?;
        if !valued
            && r.slice(r.p, tail_len)
                .iter()
                .any(|&byte| !matches!(byte, 0 | 0x40 | 0xff))
        {
            return Err(bad(format!("comp profile f64 1 at +{}", r.p)));
        }
        let value = if valued {
            let p = at_off(r.p, 16, "comp profile value offset")?;
            V::from(r.pf64(p)?)
        } else {
            V::None
        };
        r.p = tail_at
            .checked_add(tail.len())
            .ok_or_else(|| bad("comp profile tail end"))?;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("faceted", V::from(faceted)),
            ("value", value),
        ]));
    };
    let mut fl = r.byte(at_off(marker, 8, "comp profile marker flag")?)?;
    r.p = at_off(marker, 9, "comp profile marker end")?;
    let mut chooser = Ptr::Null;
    if fl == 0
        && r.pu32(r.p)
            .is_ok_and(|n| (1..=COMP_PROFILE_CHOOSER_LIMIT).contains(&n))
        && off(r.p, 4).is_some_and(|p| r.eq(p, &COMP_PROFILE_CHOOSER_HEAD))
        && r.p
            .checked_add(const { 4 + COMP_PROFILE_CHOOSER_HEAD.len() })
            .is_some_and(|p| objat(r, p))
    {
        let contour = r.pu32(r.p)?;
        r.skip(const { 4 + COMP_PROFILE_CHOOSER_HEAD.len() });
        chooser = r.ptr(Some(&["moContourChooser_c"]))?;
        r.note_contour(contour);
        ending.set("chooser", V::from(chooser.clone()));
        let chooser_reach = at_off(
            r.p,
            COMP_PROFILE_CHOOSER_REACH,
            "comp profile chooser reach",
        )?;
        let Some(run) = r.find(&M12345[..8], r.p, chooser_reach) else {
            if let Some(next) = (r.p..chooser_reach).find(|&q| {
                objat(r, q)
                    && sub(q, r.p).is_some_and(|len| r.slice(r.p, len).iter().all(|&b| b <= 2))
            }) {
                // A small word and zero bytes up to the next object, with no handle block.
                r.jump(next)?;
                return Ok(ending);
            }
            return Err(bad("comp profile -12345 after the contour chooser"));
        };
        profile_handle(r, run)?;
        if valued_profile(r, &mut ending)? || pointed_profile(r, &mut ending)? {
            return Ok(ending);
        }
        let reach = at_off(r.p, 40, "comp profile chooser f64 1 reach")?;
        let Some(at) = r.find(&1.0_f64.to_le_bytes(), r.p, reach) else {
            return Err(bad(format!(
                "comp profile f64 1 after the contour chooser at +{}",
                r.p
            )));
        };
        fl = r.byte(at_off(at, 8, "comp profile chooser flag")?)?;
        r.p = at_off(at, 9, "comp profile chooser flag end")?;
    }
    let body = if fl != 0 && r.eq(r.p, &[1]) && off(r.p, 1).is_some_and(|p| r.ffs(p, 8)) {
        // A flag of 1 and a byte 1 before the eight `ff` bytes: no compressed body.
        r.skip(1);
        0
    } else if fl != 0 {
        match blob(r)? {
            V::Bytes(b) => b.len(),
            _ => 0,
        }
    } else {
        0
    };
    let mut x = vec![0xff; 8];
    x.extend_from_slice(&[0; 6]);
    if body == 0 && r.eq(r.p, &COMP_PROFILE_BOX_HEAD) {
        // A zero byte, u32 `1`, i32 `-1`, u16 `0`, a box of four f64 and
        // zero bytes up to the next object or the owner's eight `ff` bytes.
        r.skip(COMP_PROFILE_BOX_HEAD.len());
        f64s(r, 4)?;
        let Some(z) = (0..=COMP_PROFILE_VALUE_REACH)
            .find(|&z| r.zeros(r.p, z) && off(r.p, z).is_some_and(|p| objat(r, p) || r.ffs(p, 8)))
        else {
            return Err(bad("comp profile box tail"));
        };
        r.skip(z);
    } else {
        r.expect_bytes(&x, "comp profile ff")?;
        let head = &COMP_PROFILE_BOX_HEAD[1..];
        let values_at = r.p.checked_add(head.len()).and_then(|p| p.checked_add(32));
        let lead = values_at.and_then(|values_at| {
            (0..=COMP_PROFILE_LOFT_ZEROS).find(|&z| {
                r.zeros(values_at, z)
                    && (0..COMP_PROFILE_LOFT_VALUES).all(|i| {
                        values_at
                            .checked_add(z)
                            .and_then(|p| 8_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                            .is_some_and(|p| r.pf64(p).is_ok_and(|v| v.is_finite() && v != 0.0))
                    })
            })
        });
        let head_at =
            r.pu32(r.p).is_ok_and(|w| w <= 1) && off(r.p, 4).is_some_and(|p| r.eq(p, &head[4..]));
        if let (true, Some(z)) = (body == 0 && chooser.is_obj() && head_at, lead) {
            // After the `ff` block: the box head (u32 `0` or `1`, i32 `-1`, u16 `0`), the box,
            // zero bytes and five f64.
            r.skip(head.len());
            f64s(r, 4)?;
            r.skip(z);
            f64s(r, COMP_PROFILE_LOFT_VALUES)?;
            let tail_reach = at_off(r.p, COMP_PROFILE_LOFT_TAIL_REACH, "comp profile loft reach")?;
            if let Some(next) = (r.p..tail_reach).find(|&q| {
                objat(r, q)
                    && sub(q, 2).is_some_and(|p| {
                        r.pu16(p)
                            .is_ok_and(|n| (1..=COMP_PROFILE_LOFT_CONTACTS).contains(&n))
                    })
                    && isclass(r, q, &["moWireContact_c"]).unwrap_or(false)
            }) {
                r.p = sub_at(next, 2, "comp profile loft contact")?;
            }
        }
    }
    Ok(V::map([
        ("fid", V::from(fid)),
        ("faceted", V::from(faceted)),
        ("chooser", V::from(chooser)),
        (
            "body",
            V::Int(i64::try_from(body).map_err(|_| bad("body length exceeds i64"))?),
        ),
    ]))
}

const COMP_PROFILE_LOFT_TAIL_REACH: usize = 512;
const COMP_PROFILE_LOFT_ZEROS: usize = 128;
const COMP_PROFILE_LOFT_VALUES: usize = 5;
const COMP_PROFILE_LOFT_CONTACTS: u16 = 64;

/// The words after a wire contact's first point: u32 `0`, u32 `1` and i32
/// `-1`.
const WIRE_CONTACT_HEAD: [u8; 12] = [0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];

/// The largest of the two words a wire contact can write after u32 `0` and u32 `1`.
const WIRE_CONTACT_WORD_MAX: u32 = 2;

const WIRE_CONTACTS: u16 = 4096;

/// `moWireContact_c` (`wirecontact`): three f64 and the words after them, or
/// a contact list.
pub(crate) fn wirecontact(r: &mut Reader<'_>) -> Res<V> {
    if r.pu16(r.p).is_ok_and(|n| (1..=WIRE_CONTACTS).contains(&n))
        && off(r.p, 2).is_some_and(|p| objat(r, p))
    {
        // A little-endian u16 count and that many `moContactData_c`.
        let n = r.u16()?;
        let mut contacts = Vec::new();
        for _ in 0..n {
            contacts.push(V::from(r.ptr(None)?));
        }
        return Ok(V::List(contacts));
    }
    let a = f64s(r, 3)?;
    let bare = const { WIRE_CONTACT_HEAD.len() + 4 };
    if r.eq(r.p, &WIRE_CONTACT_HEAD)
        && r.p
            .checked_add(WIRE_CONTACT_HEAD.len())
            .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= 1))
        && off(r.p, bare).is_some_and(|p| objat(r, p))
    {
        // A u32 flag (`0` or `1`) in place of u16 `2` and the second point.
        r.skip(WIRE_CONTACT_HEAD.len());
        let flag = r.u32()?;
        return Ok(V::List(vec![a, V::from(flag)]));
    }
    if r.eq(r.p, &WIRE_CONTACT_HEAD[..8])
        && (0..2).all(|i| {
            r.p.checked_add(8)
                .and_then(|p| 4_usize.checked_mul(i).and_then(|d| p.checked_add(d)))
                .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= WIRE_CONTACT_WORD_MAX))
        })
        && off(r.p, 16).is_some_and(|p| objat(r, p))
    {
        // u32 `0`, u32 `1` and two small u32 before the next object.
        r.skip(8);
        let words = V::List(vec![V::from(r.u32()?), V::from(r.u32()?)]);
        return Ok(V::List(vec![a, words]));
    }
    r.expect_bytes(
        &[0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 2, 0],
        "wire contact 0 1 -1 2",
    )?;
    let b = f64s(r, 3)?;
    // The word after it is the cross-section reference's class tag.
    Ok(V::List(vec![a, b]))
}

/// `sgDimEntityHelpData_c` (`dimentityhelp`): a dimension's helper data on a
/// spline operand: f64 (a curve parameter), u32 0; on a surface operand, two f64 (its
/// parameters) and u32 0.
pub(crate) fn dimentityhelp(r: &mut Reader<'_>) -> Res<V> {
    let t = r.f64()?;
    if (!r.zeros(r.p, 4)
        || (off(r.p, 8).is_some_and(|p| r.zeros(p, 6))
            && off(r.p, 14).is_some_and(|p| r.ffs(p, 8))))
        && r.pf64(r.p).is_ok_and(|v| v.is_finite() && v != 0.0)
        && off(r.p, 8).is_some_and(|p| r.zeros(p, 4))
    {
        let s = r.f64()?;
        r.skip(4);
        return Ok(V::List(vec![V::from(t), V::from(s)]));
    }
    r.expect_zeros(4, "dim entity help u32 0")?;
    Ok(V::from(t))
}

pub(crate) fn dimtext(reader: &mut Reader<'_>) -> Res<V> {
    let at = reader.open.last().map_or(reader.p, |(_, at)| *at);
    let kind = reader.cstring()?;
    let (x, y, z) = (reader.f64()?, reader.f64()?, reader.f64()?);
    let pos = V::List(vec![V::from(x), V::from(y), V::from(z)]);
    reader.u32()?;
    let fmt = reader.ptr(None)?;
    let inline_outline = if fmt.is_null() {
        Some(Arc::new(outlines(reader)?.1))
    } else {
        None
    };
    let format_at = match &fmt {
        Ptr::Obj { .. } => reader.char_formats.last().map(|format| format.at),
        Ptr::Ref { index, .. } => reader.positions.get(index).copied(),
        Ptr::Null => None,
    };
    let format = format_at.and_then(|format_at| {
        reader
            .char_formats
            .iter()
            .rfind(|format| format.at == format_at)
            .cloned()
    });
    let mut text = WalkedText {
        outline: inline_outline.unwrap_or_else(|| {
            format
                .as_ref()
                .map(|format| format.outline.clone())
                .unwrap_or_default()
        }),
        characters: Vec::new(),
        at,
        content: kind.clone(),
        position: [x, y, z],
        format,
        on_path: false,
    };
    reader.u32()?;
    reader.u32()?;
    let mask = reader.u32()?;
    if mask > 4096 {
        return Err(bad("text character count"));
    }
    if mask != 0 {
        let mut positions = Vec::new();
        for _ in 0..mask {
            positions.push([reader.f64()?, reader.f64()?, reader.f64()?]);
        }
        let mut loops = Vec::new();
        for _ in 0..mask {
            loops.push(reader.u32()?);
        }
        for (position, loops) in positions.into_iter().zip(loops) {
            text.characters.push(WalkedCharacter {
                position,
                loops,
                normal: [reader.f64()?, reader.f64()?, reader.f64()?],
            });
        }
        reader.u32()?;
        reader.expect_zeros(4, "text flags 0")?;
    }
    reader.f64()?;
    reader.f64()?;
    reader.expect_zeros(18, "text 18 zero")?;
    if reader.f64()? != 1.0 {
        return Err(bad("text f64 1"));
    }
    reader.expect_zeros(4, "text u32 0")?;
    if reader.eq(reader.p, &STRING_MARKER) {
        reader.cstring()?;
        reader.expect_bytes(&[1, 0, 0, 0, 1, 0, 0, 0], "text 1 1")?;
        reader.texts.push(text);
        return Ok(V::map([("text", V::Str(kind)), ("pos", pos)]));
    }
    reader.st.sk.set_byref(true);
    let path = reader.ptr(None);
    reader.st.sk.set_byref(false);
    let path = path?;
    let (body, form) = text_path_body(reader, reader.p)?;
    if form == PathBlock::Searched {
        reader.layout_assumptions.push(
            "text path: assume the first compressed body header before the next class tag, \
             within 512 bytes of the path's references, ends the path's geometry block"
                .into(),
        );
    }
    reader.p = body;
    blob(reader)?;
    reader.cstring()?;
    reader.expect_bytes(&[1, 0, 0, 0, 1, 0, 0, 0], "text 1 1")?;
    text.on_path = true;
    reader.texts.push(text);
    Ok(V::map([
        ("text", V::Str(kind)),
        ("pos", pos),
        ("path", V::from(path)),
    ]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathBlock {
    Line,
    Searched,
}

/// Where a text path's compressed body starts, for references that end at
/// `after_path`, and how it was found. A line reference's geometry block
/// comes first: six f64 and nine zero bytes, after a u32 `0` when the
/// reference writes one. Another block (after an arc, or references holding
/// further records) ends at the first body header within
/// [`TEXT_PATH_BODY_REACH`] bytes with no class tag between the references
/// and the header; the header's own bytes can read as a class tag, so the
/// tag search stops before each candidate.
fn text_path_body(reader: &Reader<'_>, after_path: usize) -> Res<(usize, PathBlock)> {
    let line_form = [0_usize, 4]
        .into_iter()
        .filter(|&gap| reader.zeros(after_path, gap))
        .filter_map(|gap| {
            after_path
                .checked_add(gap)
                .and_then(|p| p.checked_add(TEXT_PATH_LINE_BLOCK))
        })
        .find(|&at| {
            sub(at, TEXT_PATH_LINE_ZEROS).is_some_and(|p| reader.zeros(p, TEXT_PATH_LINE_ZEROS))
                && body_header_at(reader, at).unwrap_or(false)
        });
    if let Some(at) = line_form {
        return Ok((at, PathBlock::Line));
    }
    let reach = at_off(after_path, TEXT_PATH_BODY_REACH, "text path reach")?;
    for at in after_path..reach {
        if !body_header_at(reader, at).unwrap_or(false) {
            continue;
        }
        let gap = sub_at(at, after_path, "text path offset")?;
        if super::feature::next_object_within(reader, after_path, gap)?.is_some() {
            break;
        }
        return Ok((at, PathBlock::Searched));
    }
    Err(bad("text path: no body"))
}

const TEXT_PATH_LINE_ZEROS: usize = 9;

/// The bytes of a line reference's geometry block: six f64 and
/// [`TEXT_PATH_LINE_ZEROS`] zero bytes.
const TEXT_PATH_LINE_BLOCK: usize = 6 * 8 + TEXT_PATH_LINE_ZEROS;

const TEXT_PATH_BODY_REACH: usize = 512;

fn body_header_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if at.checked_add(10).is_none_or(|end| end > r.len())
        || r.pu32(at_off(at, 1, "body header offset")?)? <= 5
    {
        return Ok(false);
    }
    super::feature::isblob(r, at)
}

const CHAR_FORMAT_FLAG_MAX: u32 = 2;

/// `utCharFormat_c` (`charformat`): the font, the cap height, or f64 `-1`
/// and the point size in the next slot, six further slots and the outlines.
/// The format is recorded in [`Reader::char_formats`] by its tag position,
/// where a later text's back-reference finds it.
pub(crate) fn charformat(r: &mut Reader<'_>) -> Res<V> {
    let at = r.open.last().map_or(r.p, |(_, at)| *at);
    let f = r.cstring()?;
    let height = r.f64()?;
    let points = r.pu32(r.p)?;
    for _ in 0..7 {
        r.f64()?;
    }
    let (mut o, outline) = outlines(r)?;
    o.set("font", V::Str(f.clone()));
    o.set("height", V::from(height));
    let size = if height == POINT_SIZED {
        TextSize::Points(points)
    } else {
        TextSize::CapHeight(height)
    };
    r.char_formats.push(WalkedCharFormat {
        at,
        font: f,
        size,
        outline: Arc::new(outline),
    });
    Ok(o)
}

const POINT_SIZED: f64 = -1.0;

/// `outlines`: a character format's flag and four f64, then the glyph
/// outlines.
fn outlines(r: &mut Reader<'_>) -> Res<(V, GlyphOutline)> {
    let mut outline = GlyphOutline::default();
    let flag = r.u32()?;
    if flag > CHAR_FORMAT_FLAG_MAX && r.u32()? > 1 {
        return Err(bad("char format flag"));
    }
    for _ in 0..4 {
        r.f64()?;
    }
    let n = r.u32()?;
    if n > 100_000 {
        return Err(bad("glyph loop count"));
    }
    let mut s: u64 = 0;
    for _ in 0..n {
        let count = r.u32()?;
        outline.loop_segment_counts.push(count);
        s = s
            .checked_add(u64::from(count))
            .ok_or_else(|| bad("glyph segment count overflow"))?;
    }
    if s > 1_000_000 {
        return Err(bad("glyph segment count"));
    }
    for _ in 0..s {
        outline.segment_kinds.push(r.u32()?);
    }
    let mut p: u64 = 0;
    for _ in 0..s {
        let count = r.u32()?;
        outline.segment_point_counts.push(count);
        p = p
            .checked_add(u64::from(count))
            .ok_or_else(|| bad("glyph point count overflow"))?;
    }
    let left = i128::try_from(r.len())
        .map_err(|_| bad("stream length exceeds i128"))?
        .checked_sub(i128::try_from(r.p).map_err(|_| bad("position exceeds i128"))?)
        .ok_or_else(|| bad("glyph remaining byte count overflow"))?;
    let needed = i128::from(p)
        .checked_mul(24)
        .ok_or_else(|| bad("glyph point count"))?;
    if needed > left {
        return Err(bad("glyph point count"));
    }
    let point_bytes = usize::try_from(p).map_err(|_| bad("point count exceeds address space"))?;
    for _ in 0..point_bytes {
        outline.points.push([r.f64()?, r.f64()?, r.f64()?]);
    }
    Ok((
        V::map([
            ("loops", V::from(n)),
            (
                "closed_loops",
                outline
                    .closed_loop_count()
                    .map(i64::try_from)
                    .transpose()
                    .map_err(|_| bad("closed loop count exceeds i64"))?
                    .map_or(V::None, V::Int),
            ),
            (
                "segments",
                V::Int(i64::try_from(s).map_err(|_| bad("segment count exceeds i64"))?),
            ),
            (
                "points",
                V::Int(i64::try_from(p).map_err(|_| bad("point count exceeds i64"))?),
            ),
        ]),
        outline,
    ))
}

const ENTITY_HANDLE_OBJECTS: u32 = 64;
/// The bytes of an entity-handle entry after its component's tag.
const ENTITY_HANDLE_ENTRY_TAIL: usize = 8;

const ENTITY_CHAIN_LEAD: usize = 16;

/// `sgEntHandleData_c` (`enthandledata`): a block's entity-handle table. u32 `0`, a u32, 22-byte entries (a
/// handle class token and 20 bytes of data) until a null token, sixteen zero bytes and two u32 with
/// that many sketch chains when they are non-zero, then a zero run, u32 `3` and either a
/// compressed body or u32 `1`, seven bytes and a u64. Each entry of the table is two objects and
/// takes two object indices.
fn enthandledata(r: &mut Reader<'_>) -> Res<()> {
    if r.u32()? != 0 {
        return Err(bad("entity handle data u32 0"));
    }
    r.u32()?;
    let mut entries = 0_u32;
    loop {
        let w = r.pu16(r.p)?;
        if w == 0 {
            break;
        }
        let handle = r
            .tagged_class_at(r.p)
            .filter(|name| name.ends_with("Handle"))
            .cloned();
        let Some(handle) = handle else {
            return Err(bad(format!("entity handle token {w:#x}")));
        };
        entries = entries
            .checked_add(1_u32)
            .ok_or_else(|| bad("entity handle object count"))?;
        if entries > ENTITY_HANDLE_OBJECTS {
            return Err(bad("entity handle object count"));
        }
        // Each entry is a handle object; its component after the handle's body
        // is a further object when it is written with a class tag.
        r.objs.insert(r.counter, handle);
        r.bump_counter()?;
        let component = r
            .tag_end(r.p)
            .checked_add(HANDLE_BODY)
            .ok_or_else(|| bad("entity handle component"))?;
        if let Some(class) = r.tagged_class_at(component).cloned() {
            r.objs.insert(r.counter, class);
            r.bump_counter()?;
        }
        r.p = r
            .tag_end(component)
            .checked_add(ENTITY_HANDLE_ENTRY_TAIL)
            .ok_or_else(|| bad("entity handle entry tail"))?;
    }
    if r.zeros(r.p, ENTITY_CHAIN_LEAD)
        && r.pu32(at_off(r.p, ENTITY_CHAIN_LEAD, "entity handle chain lead")?)? != 0
    {
        r.skip(ENTITY_CHAIN_LEAD);
        r.u32()?;
        let chains = r.u32()?;
        if chains > ENTITY_HANDLE_OBJECTS {
            return Err(bad("entity handle chain count"));
        }
        for _ in 0..chains {
            r.ptr(None)?;
        }
    }
    let limit = r.p.checked_add(80).map_or(r.len(), |end| end.min(r.len()));
    let mut j = r.p;
    while off(j, 4).is_some_and(|end| end <= limit)
        && !(r.eq(j, &[3, 0, 0, 0]) || r.eq(j, &[7, 0, 0, 0]))
    {
        j = at_off(j, 1, "entity handle tail")?;
    }
    if j.checked_add(4).is_none_or(|end| end > limit) {
        return Err(bad(format!("entity handle tail 3 at +{}", r.p)));
    }
    let tail_zeros = sub_at(j, r.p, "entity handle tail offset")?;
    if !r.zeros(r.p, tail_zeros) {
        return Err(bad("entity handle tail zeros"));
    }
    r.p = at_off(j, 4, "entity handle tail end")?;
    if r.byte(r.p)? == 0 {
        let a = r.pu32(at_off(r.p, 1, "entity handle blob size")?)?;
        let b = r.pu32(at_off(r.p, 6, "entity handle blob payload")?)?;
        if a.checked_sub(5) == Some(b) {
            blob(r)?;
            return Ok(());
        }
    }
    if r.u32()? != 1 {
        return Err(bad("entity handle tail 1"));
    }
    r.expect_zeros(7, "entity handle 7 zero")?;
    if off(r.p, 4).is_some_and(|p| r.zeros(p, 2))
        && off(r.p, ENTITY_HANDLE_SHORT_TAIL).is_some_and(|p| known_handle_at(r, p))
    {
        // A u32 and u16 `0` in place of the u64, then the block's handle.
        r.skip(ENTITY_HANDLE_SHORT_TAIL);
    } else {
        r.u64()?;
    }
    Ok(())
}

const ENTITY_HANDLE_SHORT_TAIL: usize = 6;

/// The bytes before a nested block instance's repeated identifier: the
/// identifier, a u32 and u16 `0`.
const NESTED_INSTANCE_HEAD: usize = 10;

/// Whether a nested block instance starts at `at`: an identifier, a u32,
/// u16 `0`, the identifier again and the instance marker.
fn nested_instance_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let head_at = at_off(at, NESTED_INSTANCE_HEAD, "nested instance head")?;
    let pad_at = at_off(at, 8, "nested instance pad")?;
    let attr_at = at_off(head_at, 4, "nested instance attr")?;
    Ok(r.pu32(at)? == r.pu32(head_at)? && r.zeros(pad_at, 2) && isattr(r, attr_at))
}

fn block_instance(r: &mut Reader<'_>) -> Res<Vec<(&'static str, V)>> {
    if !isattr(r, r.p) {
        return Err(bad("sgBlock instance marker"));
    }
    r.skip(17);
    r.u32()?;
    r.expect_bytes(&[0, 0], "sgBlock head zeros")?;
    for _ in 0..4 {
        r.u16()?;
    }
    if !r.eq(r.p, &[0x00, 0x00, 0x80, 0xbf]) {
        return Err(bad("sgBlock instance f32"));
    }
    r.skip(4);
    r.ptr(None)?;
    r.u16()?;
    r.skip(9);
    r.f64()?;
    r.expect_zeros(8, "sgBlock instance 8 zero")?;
    let mut axes = Vec::with_capacity(9);
    for _ in 0..9 {
        axes.push(V::F(r.f64()?));
    }
    let identity = r.u32()?;
    r.u32()?;
    let mut origin = Vec::with_capacity(3);
    for _ in 0..3 {
        origin.push(V::F(r.f64()?));
    }
    let scale = r.f64()?;
    let mirror_low = r.u32()?;
    let mirror_high = r.u32()?;
    for _ in 0..9 {
        r.f64()?;
    }
    r.f64()?;
    Ok(vec![
        ("axes", V::List(axes)),
        ("identity", V::Int(i64::from(identity))),
        ("origin", V::List(origin)),
        ("scale", V::F(scale)),
        ("mirror_low", V::Int(i64::from(mirror_low))),
        ("mirror_high", V::Int(i64::from(mirror_high))),
    ])
}

const SG_BLOCK_NULL_REACH: usize = 96;

/// `sgBlock` (`sgblock`): a block's geometry in a sketch. u32 `0` and the instance identifier, the sketch-block
/// instance record (marker prefix, f64 `1` at +48, eight zero bytes, nine f64 at +64, the flags at +136, the origin
/// at +144, the scale at +168, the mirror word at +176 and the box triples at +184, +208 and +232), one f64, u32 `0`,
/// the nested instances, a count and that many (block, entity, sketch entity) triples, a u32, a point or line handle, the entity-handle table,
/// then the block's plane and its profile feature.
pub(crate) fn sgblock(r: &mut Reader<'_>) -> Res<V> {
    if r.u32()? != 0 {
        return Err(bad("sgBlock u32 0"));
    }
    let iid = r.u32()?;
    let placement = block_instance(r)?;
    let mut instances = 1_i64;
    if r.u32()? != 0 {
        return Err(bad("sgBlock list u32 0"));
    }
    while nested_instance_at(r, r.p)? {
        r.skip(NESTED_INSTANCE_HEAD);
        r.bump_counter()?;
        r.u32()?;
        block_instance(r)?;
        instances = instances
            .checked_add(1_i64)
            .ok_or_else(|| bad("sgBlock instances overflow"))?;
        if r.u32()? != 0 {
            return Err(bad("sgBlock list u32 0"));
        }
    }
    let n = r.u32()?;
    if n > 4096 {
        return Err(bad("sgBlock triples"));
    }
    for _ in 0..n {
        r.u32()?;
        r.u32()?;
        r.u32()?;
    }
    r.u32()?;
    let handle = r.ptr(Some(&["sgPointHandle", "sgLineHandle"]))?;
    if handle.is_null() && !r.eq(r.p, &[0xff, 0xff]) {
        // No handle and no entity-handle table: words up to the block's plane and profile.
        let reach = at_off(r.p, SG_BLOCK_NULL_REACH, "sgBlock null reach")?;
        let Some(next) = (r.p..reach).find(|&q| objat(r, q)) else {
            return Err(bad(format!("sgBlock without handle at +{}", r.p)));
        };
        let len = sub_at(next, r.p, "sgBlock null words len")?;
        let words = r.slice(r.p, len).to_vec();
        r.jump(next)?;
        r.ptr(None)?;
        r.ptr(None)?;
        let mut block = V::map([
            ("id", V::from(i64::from(iid))),
            ("n", V::from(i64::from(n))),
            ("instances", V::from(instances)),
            ("words", V::Bytes(words)),
        ]);
        for (key, value) in placement {
            block.set(key, value);
        }
        return Ok(block);
    }
    let class = Arc::<str>::from("sgEntHandleData_c");
    if r.eq(r.p, &[0xff, 0xff]) {
        r.skip(2);
        r.u16()?;
        let len = usize::from(r.u16()?);
        let name = r.slice(r.p, len).to_vec();
        r.skip(len);
        if name.as_slice() != b"sgEntHandleData_c" {
            return Err(bad("sgBlock handle data class"));
        }
        r.known.insert(r.counter, class.clone());
        r.bump_counter()?;
    } else {
        if r.tagged_class_at(r.p) != Some(&class) {
            return Err(bad("sgBlock handle data declaration"));
        }
        r.p = r.tag_end(r.p);
    }
    r.objs.insert(r.counter, class);
    r.bump_counter()?;
    enthandledata(r)?;
    r.ptr(None)?;
    r.ptr(None)?;
    let mut block = V::map([
        ("id", V::from(i64::from(iid))),
        ("n", V::from(i64::from(n))),
        ("instances", V::from(instances)),
    ]);
    for (key, value) in placement {
        block.set(key, value);
    }
    Ok(block)
}

/// Whether eight zero bytes, seven finite f64 whose first is positive and last
/// three are a unit direction, and a zero byte follow at the read position.
fn axis_tail_follows(r: &Reader<'_>) -> bool {
    let Some(values) = r.p.checked_add(8) else {
        return false;
    };
    let Some(end) = values.checked_add(56) else {
        return false;
    };
    r.zeros(r.p, 8)
        && matches!(r.byte(end), Ok(0))
        && crate::axis_tail::AxisTail::at(r.slice(values, 56), 0).is_some()
}

/// The zero bytes after the version of a reference axis handle block with
/// two i32 `-12345`.
const AXIS_TWO_FORM_ZEROS: usize = 8;

const END_DIRECTION_PLANE_TAIL: usize = 14;

/// The bytes of a reference curve's flag tail after its handle block: eight zero bytes, f64 `1`,
/// a flag byte and eight `ff` bytes.
const REF_CURVE_FLAG_TAIL: usize = 25;

const REF_AXIS_GEOMETRY_REACH: usize = 200;
/// The zero bytes between a reference curve's handle block version and its
/// f64 `1`.
const REF_CURVE_SCALE_LEAD: usize = 16;
/// The most zero bytes after that curve's two i32 `-1`.
const REF_CURVE_TAIL_ZEROS: usize = 16;
const REF_CURVE_GEOMETRY_REACH: usize = 400;

fn entity_body_at(r: &Reader<'_>, q: usize) -> bool {
    let entity = r
        .tagged_class_at(q)
        .is_some_and(|c| matches!(&**c, "moCompFace_c" | "moCompEdge_c" | "moCompVertex_c"));
    !entity || objat(r, r.tag_end(q))
}

fn ref_curve_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let scale = at.checked_add(REF_CURVE_SCALE_LEAD)?;
    let ok = r.zeros(at, REF_CURVE_SCALE_LEAD)
        && r.pf64(scale).is_ok_and(|v| v == 1.0)
        && off(scale, 8).is_some_and(|p| r.byte(p).is_ok_and(|b| b <= 1))
        && off(scale, 9).is_some_and(|p| r.ffs(p, 8));
    let zeros = scale.checked_add(17)?;
    ok.then(|| zeros.checked_add(r.zero_run(zeros, REF_CURVE_TAIL_ZEROS)))
        .flatten()
}

/// The zero bytes between an in-context axis's context component and its i32 `-1`.
const IN_CONTEXT_AXIS_LEAD: usize = 12;
/// The zero bytes between that `-1` and the line.
const IN_CONTEXT_AXIS_GAP: usize = 8;
const IN_CONTEXT_AXIS_VALUES: usize = 7;

const NEXT_REFERENCES: &[&str] = &[
    "moLineRef_w",
    "moPlaneRef_w",
    "moPointRef_w",
    "moSingleFaceRef_w",
    "moCylinderRef_w",
];

pub(crate) fn comprefaxis(r: &mut Reader<'_>) -> Res<V> {
    let reach = if r.last_class().is_some_and(|c| &*c == "moCompRefCurve_c") {
        REF_CURVE_GEOMETRY_REACH
    } else {
        REF_AXIS_GEOMETRY_REACH
    };
    let component = r.obj(Some(UCS))?;
    if r.st.mate
        && component
            .value()
            .is_some_and(|value| value.get("instance").as_str().is_some())
    {
        return Ok(V::map([("component", V::from(component))]));
    }
    if isclass(r, r.p, &["moFacetedData_c"])? {
        return Ok(V::map([(
            "faceted",
            V::from(r.ptr(Some(&["moFacetedData_c"]))?),
        )]));
    }
    let fid = r.u32()?;
    r.u32()?;
    if r.st.mate && mate_selection_start(r, r.p) == Some(r.p) {
        return Ok(V::map([
            ("component", V::from(component)),
            ("fid", V::from(fid)),
        ]));
    }
    if !r.st.mate && context_component_at(r, r.p, true) {
        // The in-context form: u16 `0`, u16 `0` or `1` and a context component (with the
        // version), twelve zero bytes and i32 `-1`; then u16 `0` before the backed-up object of a
        // sketch's reference, or eight zero bytes, the line (seven f64) and a zero byte.
        let snapshot = r.snapshot();
        r.skip(4);
        let context = r.ptr(None)?;
        let minus_one = at_off(r.p, IN_CONTEXT_AXIS_LEAD, "in-context axis lead")?;
        let after = at_off(minus_one, 4, "in-context axis after")?;
        if r.zeros(r.p, IN_CONTEXT_AXIS_LEAD) && r.ffs(minus_one, 4) {
            if r.zeros(after, 2) && off(after, 2).is_some_and(|p| objat(r, p)) {
                r.p = at_off(after, 2, "in-context axis obj")?;
                return Ok(V::map([
                    ("component", V::from(component)),
                    ("fid", V::from(fid)),
                    ("context", V::from(context)),
                ]));
            }
            let line_at = at_off(after, IN_CONTEXT_AXIS_GAP, "in-context axis gap")?;
            let end = at_off(line_at, 8 * IN_CONTEXT_AXIS_VALUES, "in-context axis end")?;
            if r.zeros(after, IN_CONTEXT_AXIS_GAP) && r.zeros(end, 1) {
                r.p = line_at;
                let line = f64s(r, IN_CONTEXT_AXIS_VALUES)?;
                r.skip(1);
                return Ok(V::map([
                    ("component", V::from(component)),
                    ("fid", V::from(fid)),
                    ("context", V::from(context)),
                    ("line", line),
                ]));
            }
        }
        r.restore(snapshot);
    }
    let start_12 = at_off(r.p, 12, "reference axis handle start")?;
    let reach_40 = at_off(r.p, 40, "reference axis handle reach")?;
    let valued = (start_12..reach_40).find(|&q| {
        sub(q, 12).is_some_and(|p| r.zeros(p, 12))
            && off(q, 12).is_some_and(|p| r.zeros(p, 4))
            && off(q, 16).is_some_and(|p| isver(r, p))
    });
    let two = (r.p..reach_40)
        .find(|&q| {
            r.eq(q, &M12345[..8])
                && off(q, 8).is_some_and(|p| r.zeros(p, 4))
                && off(q, 12).is_some_and(|p| handle_version(r, p))
        })
        .and_then(|q| q.checked_sub(4));
    let three = r.find(&M12345, r.p, reach_40).or(valued);
    let Some(j) = three.or(two) else {
        return Err(bad("reference axis: no handle block"));
    };
    r.p = at_off(j, 12, "reference axis handle version")?;
    r.expect_zeros(4, "axis u32 0")?;
    let version = r.u32()?;
    let tail =
        ref_curve_tail_end(r, r.p).filter(|_| three.is_none() && reach == REF_CURVE_GEOMETRY_REACH);
    if let Some(end) = tail {
        let flag_at = at_off(r.p, REF_CURVE_SCALE_LEAD + 8, "ref curve flag")?;
        let flag = r.byte(flag_at)?;
        r.p = end;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("version", V::from(version)),
            ("flag", V::from(flag)),
        ]));
    }
    if three.is_none() {
        if let Some(name) = r.string_after_zeros(r.p, CSEH_NAME_REACH) {
            // Zero bytes and the entity's name in place of the geometry.
            r.p = name;
            let name = r.cstring()?;
            return Ok(V::map([("fid", V::from(fid)), ("name", V::Str(name))]));
        }
        // Two i32 `-12345` and eight zero bytes before the geometry.
        r.expect_zeros(AXIS_TWO_FORM_ZEROS, "axis zero bytes")?;
    } else if r.eq(r.p, &zeros12_then(&[0xff; 4])) {
        r.skip(16);
        if r.zeros(r.p, 8)
            && off(r.p, 8).is_some_and(|p| r.pf64(p).is_ok_and(|v| v == 1.0))
            && off(r.p, 16).is_some_and(|p| r.byte(p).is_ok_and(|flag| flag <= 1))
            && off(r.p, 17).is_some_and(|p| r.ffs(p, 8))
        {
            // Eight zero bytes, f64 `1`, a flag byte and eight `ff` bytes: the owner's values
            // follow.
            r.skip(REF_CURVE_FLAG_TAIL);
            let flag = r.byte(sub_at(r.p, 9, "ref curve flag offset")?)?;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("version", V::from(version)),
                ("flag", V::from(flag)),
            ]));
        }
    } else {
        r.expect_zeros(12, "axis 12 zero")?;
    }
    if axis_tail_follows(r) {
        // The axis tail of a handle block that ends at the version word: no
        // object lies between the reference and the tail. Stop four bytes
        // into the eight zero bytes so that `axistail` reads it.
        r.skip(4);
        return Ok(V::map([("fid", V::from(fid))]));
    }
    let reach_400 = at_off(r.p, 400, "reference axis geometry reach")?;
    let k = (r.p..reach_400).find(|&q| objat(r, q) && entity_body_at(r, q));
    match k {
        Some(k) if sub(k, r.p).is_some_and(|d| d <= reach) => {
            r.jump(k)?;
            Ok(V::map([("fid", V::from(fid))]))
        }
        _ if r.zeros(r.p, 4) && off(r.p, 4).is_some_and(|p| !r.zeros(p, 8)) => {
            r.skip(4);
            Ok(V::map([("fid", V::from(fid))]))
        }
        _ => Err(bad("reference axis geometry")),
    }
}

/// The bytes a position group's mate reference writes after its entity:
/// zero bytes, the entity words up to three i32 `-12345`, u32 `0`, a version
/// slot, twelve zero bytes, four f64 and u32 `0`.
fn mate_reference_tail(reader: &mut Reader<'_>, entry: Ptr) -> Res<V> {
    let reach = at_off(reader.p, MATE_REFERENCE_REACH, "mate reference reach")?;
    let Some(run) = reader.find(&M12345, reader.p, reach) else {
        return Err(bad("mate reference -12345"));
    };
    reader.p = run;
    handle_run(reader)?;
    let frame = f64s(reader, 4)?;
    reader.expect_zeros(4, "mate reference tail u32 0")?;
    Ok(V::List(vec![V::from(entry), frame]))
}

pub(crate) fn blockinst(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class().ok_or(Stop::End(r.p))?;
    let n = feature(r, &c)?;
    if r.zeros(r.p, 2) {
        r.skip(2);
        r.skip(16);
    } else {
        // The definition's reference and words in place of u16 `0` and sixteen bytes.
        let reach = at_off(r.p, BLOCK_INSTANCE_HEAD_REACH, "block instance head reach")?;
        let Some(at) = (r.p..reach).find(|&q| {
            r.eq(q, &[0, 0, 1, 0])
                && off(q, 4).is_some_and(|p| isclass(r, p, &["moAbsolutePoint_c"]).unwrap_or(false))
        }) else {
            return Err(bad(format!("block instance head at +{}", r.p)));
        };
        r.jump(at)?;
    }
    r.expect_bytes(&[0, 0, 1, 0], "block instance 0 1")?;
    r.ptr(Some(&["moAbsolutePoint_c"]))?;
    let short_at = at_off(r.p, BLOCK_INSTANCE_SHORT_TAIL, "block instance tail")?;
    let tail = if isclass(r, short_at, &["moSketchBlockInst_c"])? {
        BLOCK_INSTANCE_SHORT_TAIL
    } else {
        BLOCK_INSTANCE_TAIL
    };
    r.skip(tail);
    Ok(n)
}

/// How far a block instance's head can run to the `00 00 01 00` before its insertion point.
const BLOCK_INSTANCE_HEAD_REACH: usize = 48;
const BLOCK_INSTANCE_TAIL: usize = 160;
const BLOCK_INSTANCE_SHORT_TAIL: usize = 159;
