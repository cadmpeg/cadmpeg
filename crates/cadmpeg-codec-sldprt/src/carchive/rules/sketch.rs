//! Sketch rules: the inline entity record, handle objects,
//! `sgSketch`, its tail and the objects a sketch refers to.

/// The bytes of the f64 `-1` a curve record holds after its endpoint indices.
const F64_MINUS_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf];

/// Where a record's object pointer stands from the start of its attribute record.
const RECORD_OBJECT_AT: usize = 35;

/// The coordinate masks of a point record: two coordinates (`0x1e`, `0x1f`) or three (`0x0e`).
const POINT_COORDINATE_MASKS: [u16; 3] = [0x001e, 0x001f, 0x000e];

/// Whether the record at the reader's position, an attribute record that holds an object pointer
/// at +35, is a point record projected from outside the sketch that stands among the curve
/// records: a coordinate mask follows the head where a curve holds its endpoint indices, and the
/// f64 `-1` of a curve is absent. The read position is unchanged.
fn listed_point_follows(r: &mut Reader<'_>) -> Res<bool> {
    if r.eq(r.p + RECORD_OBJECT_AT, &[0, 0]) {
        return Ok(false);
    }
    r.look_ahead(point_mask_after_head)
}

/// Skips the gap between two counted records that holds a u32 other than zero: eight zero
/// bytes, that u32 and the u32 index of the next record, in front of its attribute record. A
/// record's own reading already skips the gap that holds zero there.
fn skip_record_gap(r: &mut Reader<'_>) -> Res<()> {
    if r.zeros(r.p, 8) && (1..16).contains(&r.pu32(r.p + 12)?) && isattr(r, r.p + 16) {
        r.skip(16);
    }
    Ok(())
}

/// Whether a coordinate mask and no curve ending follow the head of the record at the reader's
/// position.
fn point_mask_after_head(r: &mut Reader<'_>) -> Res<bool> {
    rhead(r)?;
    let mask = r.pu16(r.p)?;
    Ok(POINT_COORDINATE_MASKS.contains(&mask) && !r.eq(r.p + 8, &F64_MINUS_ONE))
}

fn pattern_handle_at(reader: &Reader<'_>, at: usize) -> bool {
    reader.pu16(at).is_ok_and(|tag| {
        known_tag(reader, tag)
            && reader
                .known
                .get(&u32::from(tag & 0x7fff))
                .is_some_and(|class| class.ends_with("Handle"))
    }) && reader.eq(at + handle_cell::SENTINEL, &[0xff; 4])
        && reader.zeros(at + handle_cell::ZERO_TAIL, 4)
}

fn pattern_member_at(reader: &Reader<'_>, at: usize) -> bool {
    let head = at + pattern_member::HEAD;
    let relation_type = if before_named_string(reader) {
        head + relation_head::RELATION_TYPE
    } else {
        if !reader
            .pu16(head + relation_head_10000::FLAG)
            .is_ok_and(|flag| flag <= 1)
        {
            return false;
        }
        head + relation_head_10000::RELATION_TYPE
    };
    reader.zeros(at, pattern_member::MINUS_ONE)
        && reader.eq(at + pattern_member::MINUS_ONE, &[0xff; 4])
        && reader.zeros(head, relation_head::ZEROS_VALUE.len())
        && reader.pu32(relation_type).is_ok_and(|kind| kind == 57)
        && pattern_handle_at(reader, at + pattern_member::FIRST_HANDLE)
        && pattern_handle_at(reader, at + pattern_member::SECOND_HANDLE)
        && reader.zeros(at + pattern_member::OPERAND_ZEROS, 6)
        && reader.eq(at + pattern_member::OPERAND_FF, &[0xff; 8])
        && reader.zeros(at + pattern_member::TAIL_ZEROS, 24)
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
    let mut at = reader.p + 2;
    for _ in 0..count {
        if !pattern_member_at(reader, at) {
            return false;
        }
        at += pattern_member::LEN;
    }
    true
}

fn block_map_follows(reader: &Reader<'_>) -> Res<bool> {
    if reader.pu32(reader.p).ok() != Some(block_map::COUNT_VALUE) {
        return Ok(false);
    }
    let identifier = reader.pu32(reader.p + block_map::IDENTIFIER)?;
    let at = reader.p + block_map::LEN;
    if identifier <= block_map::COUNT_VALUE
        || !reader.eq(at, &[0xff, 0xff])
        || !isclass(reader, at, &["sgBlock"])?
    {
        return Ok(false);
    }
    let body = at + class_head::LEN + usize::from(reader.pu16(at + class_head::NAME_LENGTH)?);
    Ok(
        reader.pu32(body + block_head::ZERO)? == block_head::ZERO_VALUE
            && reader.pu32(body + block_head::IDENTIFIER)? == identifier,
    )
}

/// Where the two i32 `-12345` of a handle block stand from the end of the component's reference, in a file whose
/// `swVersion` is below 10000.
const SHORT_BLOCK_PAIR_AT: usize = 82;

/// Where the version word of such a handle block stands.
const SHORT_BLOCK_VERSION_AT: usize = 94;

/// The bytes that precede the block's leading u32, u16 and pointer in such a file.
const SHORT_BLOCK_SKIP: usize = 54;

/// The zero bytes that lead the handle block of a `moCompVertex_c` component with a name.
const NAMED_VERTEX_LEAD: usize = 6;

/// How much nearer to the component the handle block of a vertex with a name stands in a file of
/// `swVersion` below 10000.
const NAMED_VERTEX_NEAR: usize = 4;

/// The bytes a named handle block lacks below `swVersion` 9000 before the position the reader
/// holds: its two-sentinel form states its fields from the block's own first byte.
const NAMED_HANDLE_EARLY_LEAD: usize = 4;

/// The bytes from a named handle block's start to its name.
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
    !reader.zeros(
        block + two_word::FIRST_WORD,
        two_word::RESERVED - two_word::FIRST_WORD,
    ) && reader.zeros(
        block + two_word::RESERVED,
        two_word::VERSION - two_word::RESERVED,
    ) && is_handle_block_version(reader, block + two_word::VERSION)
        && reader.zeros(block + two_word::TAIL, len - two_word::TAIL)
        && reader.eq(block + len, &[0xff, 0xfe, 0xff])
}

fn named_zero_version_block(reader: &Reader<'_>, at: usize) -> bool {
    reader.eq(at + named_handle::FIRST_SENTINEL, &M12345[..8])
        && reader.zeros(
            at + named_handle::RESERVED,
            named_handle::LEN - named_handle::RESERVED,
        )
        && reader.eq(at + named_handle::LEN, &[0xff, 0xfe, 0xff])
}

/// Whether the object being read is directly inside a spatial dimension handle.
fn in_spatial_dim_handle(r: &Reader<'_>) -> bool {
    r.open
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|(class, _)| &**class == SPATIAL_DIM_HANDLE)
}

fn compact_mirror_plane_follows(reader: &Reader<'_>) -> bool {
    let at = reader.p;
    ver_or(reader, 0) == 9000
        && reader.eq(at, &[0, 0, 2, 0, 0, 0, 1, 0, 0, 0])
        && reader.eq(at + compact_plane::SENTINELS, &M12345[..8])
        && reader.zeros(at + compact_plane::RESERVED, 16)
        && reader.eq(at + compact_plane::FRAME_FLAG, &[1])
        && reader
            .pf64(at + compact_plane::SCALE)
            .is_ok_and(|scale| scale == 1.0)
        && reader.zeros(at + compact_plane::TRAILER, 21)
}

fn compact_mirror_plane(reader: &mut Reader<'_>) -> Res<V> {
    reader.skip(compact_plane::BOUNDS);
    for _ in 0..4 {
        reader.f64()?;
    }
    let plane = f64s(reader, 6)?;
    reader.u8()?;
    for _ in 0..12 {
        reader.f64()?;
    }
    reader.f64()?;
    reader.expect_zeros(21, "compact mirror plane trailer")?;
    Ok(plane)
}

/// The zero-byte counts that follow a block definition's identity.
const BLOCK_DEFINITION_ZEROS: [usize; 2] = [6, 8];

/// The marker that starts an MFC `CString`.
const CSTRING_MARK: [u8; 3] = [0xff, 0xfe, 0xff];

/// The bytes of a sketch's settings block, which a `CString` follows.
const SETTINGS_BLOCK: usize = 76;

/// The zero bytes that can lead a sketch's settings block behind its zero word.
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

/// The length of a sketch's settings block at the reader, with the zero bytes
/// that lead it, told by where its `CString` lies.
fn settings_block_length(reader: &Reader<'_>) -> usize {
    let ver = ver_or(reader, 0);
    let mut length = if ver >= 19000 {
        78
    } else {
        settings_block(reader)
    };
    if !reader.eq(reader.p + length, &[0xff, 0xfe, 0xff]) {
        if let Some(found) = [76, 78]
            .into_iter()
            .find(|&other| reader.eq(reader.p + other, &[0xff, 0xfe, 0xff]))
        {
            length = found;
        } else if let Some(found) = (2..=SETTINGS_ZERO_LEAD).step_by(2).find_map(|lead| {
            [settings_block(reader), 76, 78]
                .into_iter()
                .find(|&other| {
                    reader.zeros(reader.p, lead)
                        && !reader.zeros(reader.p + lead, 1)
                        && reader.eq(reader.p + lead + other, &[0xff, 0xfe, 0xff])
                })
                .map(|other| lead + other)
        }) {
            // Zero bytes before the settings block.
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
    if reader.zeros(at, 4) || !at.checked_sub(4).is_some_and(|back| reader.zeros(back, 4)) {
        return false;
    }
    reader.eq(at + settings_block(reader), &CSTRING_MARK)
        || (reader.zeros(at, SETTINGS_BLOCK_LEAD)
            && reader.eq(
                at + SETTINGS_BLOCK_LEAD + settings_block(reader),
                &CSTRING_MARK,
            ))
}

mod face_support;

#[cfg(test)]
mod tests;

use super::feature::dimension::tail_displays;
use std::sync::Arc;

use super::super::reader::{
    bad, ClassTable, GlyphOutline, Ptr, Reader, Res, Stop, TextSize, WalkedCharFormat,
    WalkedCharacter, WalkedText, V,
};
use super::feature::dimension::SPATIAL_DIM_HANDLE;
use super::feature::ref_plane::bare_face_context_at;
use super::feature::{
    before_named_string, class_name_at, is_handle_block_version, FIRST_BLOCK_CONTAINER_VERSION,
};
use super::feature::{feature, isclass, isver, objat, ver_or, FFFEFF, M12345, TWO_HANDLE_RUN, UCS};
use super::refs::refblock;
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
use crate::layout::sketch_pattern_member_relation as pattern_member;
use crate::layout::sketch_relation_head_10000 as relation_head_10000;
use crate::layout::sketch_relation_head_before_10000 as relation_head;
use crate::layout::three_sentinel_box_block as sentinel_box;

/// The first `swVersion` whose two-sentinel handle blocks write eight more zero bytes after their
/// version: before a plane's box or geometry, a named handle's name or a temporary axis's values
/// (§2.3).
const HANDLE_GAP_VERSION: u32 = 9000;

/// Whether the reader's file declares a `swVersion` below [`HANDLE_GAP_VERSION`]. A stream of no
/// declared version reads as the later layout.
pub(crate) fn before_handle_gap(r: &Reader<'_>) -> bool {
    ver_or(r, HANDLE_GAP_VERSION) < HANDLE_GAP_VERSION
}

/// The rule state shared by the sketch rules.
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

    /// Whether an up-to-face block's target is being read.
    pub(crate) fn uptoface_target(self) -> bool {
        self.1 & Self::UPTOFACE_TARGET != 0
    }

    /// Sets the flag for an up-to-face block's target.
    pub(crate) fn set_uptoface_target(&mut self, value: bool) {
        if value {
            self.1 |= Self::UPTOFACE_TARGET;
        } else {
            self.1 &= !Self::UPTOFACE_TARGET;
        }
    }

    /// The flag for a cut list's body list, whose entries each end with a
    /// body trailer.
    pub(crate) fn body_list(self) -> bool {
        self.0 & Self::BODY_LIST != 0
    }

    /// Sets the flag for a cut list's body list.
    pub(crate) fn set_body_list(&mut self, value: bool) {
        self.set(Self::BODY_LIST, value);
    }

    /// The flag for a linear pattern's direction reference, an edge or a
    /// line.
    pub(crate) fn pattern_direction(self) -> bool {
        self.0 & Self::PATTERN_DIRECTION != 0
    }

    /// Sets the flag for a linear pattern's direction reference.
    pub(crate) fn set_pattern_direction(&mut self, value: bool) {
        self.set(Self::PATTERN_DIRECTION, value);
    }

    /// The flag for an entity handle list inside a dimension handle.
    pub(crate) fn handle_units(self) -> bool {
        self.0 & Self::HANDLE_UNITS != 0
    }

    /// Sets the flag for an entity handle list inside a dimension handle.
    pub(crate) fn set_handle_units(&mut self, value: bool) {
        self.set(Self::HANDLE_UNITS, value);
    }

    /// The mirror flag.
    pub(crate) fn mirror(self) -> bool {
        self.0 & Self::MIRROR != 0
    }

    /// Sets the mirror flag.
    pub(crate) fn set_mirror(&mut self, value: bool) {
        self.set(Self::MIRROR, value);
    }

    /// The by-reference flag.
    pub(crate) fn byref(self) -> bool {
        self.0 & Self::BYREF != 0
    }

    /// Sets the by-reference flag.
    pub(crate) fn set_byref(&mut self, value: bool) {
        self.set(Self::BYREF, value);
    }

    /// The last-dimension flag.
    pub(crate) fn dimlast(self) -> bool {
        self.0 & Self::DIMLAST != 0
    }

    /// Sets the last-dimension flag.
    pub(crate) fn set_dimlast(&mut self, value: bool) {
        self.set(Self::DIMLAST, value);
    }

    /// An offset chain read the offset profile.
    pub(crate) fn pgmdone(self) -> bool {
        self.0 & Self::PGMDONE != 0
    }

    /// Sets the offset-profile flag.
    pub(crate) fn set_pgmdone(&mut self, value: bool) {
        self.set(Self::PGMDONE, value);
    }

    /// A 3D sketch's records are being read.
    pub(crate) fn three_d(self) -> bool {
        self.0 & Self::THREE_D != 0
    }

    /// Sets the 3D sketch flag.
    pub(crate) fn set_three_d(&mut self, value: bool) {
        self.set(Self::THREE_D, value);
    }

    /// Whether the last object read held a `mo3DPlaneBackedUpData_c`.
    pub(crate) fn plane_3d(self) -> bool {
        self.1 & Self::PLANE_3D != 0
    }

    /// Sets the flag for a `mo3DPlaneBackedUpData_c` object.
    /// Whether the last backed-up geometry read was a cylinder (`mo3DCylinderBackedUpData_c`).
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

    /// Whether the last object read held a `moCompRefPlane_c`.
    pub(crate) fn ref_plane(self) -> bool {
        self.1 & Self::REF_PLANE != 0
    }

    /// Sets the flag for a `moCompRefPlane_c` object.
    pub(crate) fn set_ref_plane(&mut self, value: bool) {
        if value {
            self.1 |= Self::REF_PLANE;
        } else {
            self.1 &= !Self::REF_PLANE;
        }
    }

    /// Whether an end specification's direction reference is being read.
    pub(crate) fn end_direction(self) -> bool {
        self.1 & Self::END_DIRECTION != 0
    }

    /// Sets the flag for an end specification's direction reference.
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

/// Largest deviation of a stored unit vector from unit length.
const UNIT_VECTOR_TOLERANCE: f64 = 1e-6;

/// `isattr`: the 17-byte attribute record.
fn isattr(r: &Reader<'_>, p: usize) -> bool {
    r.eq(p, &[0xff, 0xff]) && r.ffs(p + 5, 4) && r.eq(p + 13, &[0x00, 0x00, 0x80, 0xbf])
}

/// A declaration word, a long tag's opening word or a class tag.
fn tagword(w: u16) -> bool {
    w == 0xffff || w == LONG_TAG || w & 0x8000 != 0
}

/// The u16 that opens a long tag or reference (u16 `0x7fff` and a u32).
const LONG_TAG: u16 = 0x7fff;

/// Three i32 -12345.
fn m3() -> [u8; 12] {
    M12345
}

/// Twelve zero bytes followed by `tail`.
fn zeros12_then(tail: &[u8]) -> Vec<u8> {
    let mut x = vec![0; 12];
    x.extend_from_slice(tail);
    x
}

/// Whether the `z` bytes at `p` are zero; true where `z` is zero.
fn zeros0(r: &Reader<'_>, p: usize, z: usize) -> bool {
    z == 0 || r.zeros(p, z)
}

fn f64s(r: &mut Reader<'_>, n: usize) -> Res<V> {
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(V::from(r.f64()?));
    }
    Ok(V::List(out))
}

/// The slot of a placeholder handle.
const HANDLE_PLACEHOLDER: u16 = 0x777f;

/// The u32 `-1` a polygon's placeholder handle writes after its i32.
const PLACEHOLDER_WORD: u32 = 0xffff_ffff;

/// A handle object whose rule returned slot `0x777f` (a placeholder).
fn is_placeholder(x: &Ptr) -> bool {
    x.is_obj() && x.value() == Some(&V::Int(0x777f))
}

/// The first `swVersion` whose handle objects write a u32 after their i32.
const HANDLE_WORD_VERSION: u32 = 7000;

/// Whether the handle objects of the reader's file write a u32 after their i32.
fn handle_word(r: &Reader<'_>) -> bool {
    ver_or(r, HANDLE_WORD_VERSION) >= HANDLE_WORD_VERSION
}

/// `sgPointHandle`, `sgLineHandle`, ... (`handle`).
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
    if !r.zeros(r.p, 8) && r.pf64(r.p + 8).is_ok_and(|v| v == -1.0) {
        return Ok(());
    }
    r.expect_zeros(8, "record zeros 2")
}

/// The bytes a curve-type-1 spline writes after its point list: eight zero
/// bytes, two f64 `-1000`, 70 zero bytes, i32 `-1` and 36 zero bytes.
const PLAIN_SPLINE_TAIL: usize = 134;
/// The offset of that tail's i32 `-1`.
const PLAIN_SPLINE_MINUS_ONE: usize = 94;
/// The f64 `-1000` a spline writes after its point list.
const SPLINE_SENTINEL: f64 = -1000.0;

/// Whether a curve-type-1 spline's fixed tail stands at the reader.
fn plain_spline_tail(r: &Reader<'_>) -> Res<bool> {
    let p = r.p;
    Ok(r.zeros(p, 8)
        && r.pf64(p + 8)? == SPLINE_SENTINEL
        && r.pf64(p + 16)? == SPLINE_SENTINEL
        && r.zeros(p + 24, PLAIN_SPLINE_MINUS_ONE - 24)
        && r.ffs(p + PLAIN_SPLINE_MINUS_ONE, 4)
        && r.zeros(
            p + PLAIN_SPLINE_MINUS_ONE + 4,
            PLAIN_SPLINE_TAIL - PLAIN_SPLINE_MINUS_ONE - 4,
        ))
}

/// The zero bytes after a sketch's record list whose last record is a
/// fit-point spline.
const FIT_LIST_TRAILERS: [usize; 8] = [8, 6, 10, 12, 14, 16, 18, 20];
/// The zero bytes after a sketch's record list whose last record is a
/// curve-type-1 spline with the fixed tail.
const PLAIN_LIST_TRAILERS: [usize; 2] = [18, 20];
/// The zero bytes after a sketch's record list whose last record is a 3D
/// plane record, longest first.
const PLANE_3D_LIST_TRAILERS: [usize; 4] = [24, 20, 14, 12];
/// The zero bytes after a sketch's record list whose last record is a spline
/// with a compressed body.
const BODY_LIST_TRAILERS: [usize; 9] = [12, 14, 16, 18, 22, 24, 34, 36, 10];
/// The zero bytes after a sketch's record list whose last record is a spline of another form.
const COUNTED_SPLINE_LIST_TRAILERS: [usize; 8] = [36, 34, 22, 24, 18, 16, 20, 10];
/// The words after a spline's control points when it writes no weights.
const SPLINE_UNWEIGHTED_HEAD: [u8; 16] =
    [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 1, 0, 0, 0];
/// The zero bytes after those words.
const SPLINE_UNWEIGHTED_ZEROS: usize = 28;
/// The most fit points a spline record counts.
const FIT_POINTS_MAX: u32 = 4096;
/// The bytes after a spline's fit points: u32 `0`, u32 `1` (or u16 `1`
/// twice) and 28 zero bytes.
const FIT_POINT_TAIL: usize = 36;

/// A spline's fit-point tail: u32 `0`, the point count *n*, the dimension
/// *d* (`2` or `3`), the parameter range, *n* parameters, *n* flag bytes twice, *n* little-endian
/// u32 indices, *n* points of *d* f64, u32 `0`, u32 `1` (or u16 `1` twice) and 28 zero bytes.
fn fit_point_tail(r: &mut Reader<'_>) -> Res<Option<V>> {
    let n = r.pu32(r.p + 4)?;
    let dim = r.pu32(r.p + 8)?;
    if !r.zeros(r.p, 4) || !(1..=FIT_POINTS_MAX).contains(&n) || !(2..=3).contains(&dim) {
        return Ok(None);
    }
    let count = usize::try_from(n).map_err(|_| bad("fit point count"))?;
    let dim = usize::try_from(dim).map_err(|_| bad("fit point dimension"))?;
    let end = r.p + 28 + 8 * count + 6 * count + 8 * dim * count;
    if !(r.zeros(end, 4)
        && (r.eq(end + 4, &[1, 0, 0, 0]) || r.eq(end + 4, &[1, 0, 1, 0]))
        && r.zeros(end + 8, FIT_POINT_TAIL - 8))
    {
        return Ok(None);
    }
    r.skip(12);
    let range = f64s(r, 2)?;
    let parameters = f64s(r, count)?;
    r.skip(2 * count);
    let mut indices = Vec::new();
    for _ in 0..count {
        indices.push(V::from(r.u32()?));
    }
    let points = f64s(r, dim * count)?;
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
/// The zero bytes after that tolerance.
const SPLINE_TOLERANCE_ZEROS: usize = 20;

/// The largest second u32 a spline record writes after its list.
const SPLINE_FLAG_MAX: u32 = 16;

/// Whether a spline record's words after its end handles stand at `at`: two
/// u16 flags, each `0` or `1`, and a small u32.
pub(crate) fn spline_flags(reader: &Reader<'_>, at: usize) -> bool {
    reader.pu16(at).is_ok_and(|w| w <= 1)
        && reader.pu16(at + 2).is_ok_and(|w| w <= 1)
        && reader.pu32(at + 4).is_ok_and(|w| w <= SPLINE_FLAG_MAX)
}

/// The zero bytes that can follow a sketch's record list when its last record is a parabola.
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
        && r.eq(at + PLANE_RECORD_NAME_AT, &PLANE_RECORD_NAME_MARK)
        && r.eq(at + PLANE_RECORD_NAME_AT + 2, &[0xff, 0xfe, 0xff]);
    (r.st.sk.plane_3d() || named)
        && r.pu32(at).is_ok_and(|w| w == 4 || w == 5)
        && r.zeros(at + 4, 7)
        && r.pf64(at + 11).is_ok_and(|v| v == 1.0)
}

/// Whether a record's pointer lets a named plane record follow it without a reference plane: a
/// null pointer or a converted entity (`sgExtEnt_c`).
fn bare_plane_owner(ext: &Ptr) -> bool {
    ext.is_null() || ext.obj_class() == Some("sgExtEnt_c")
}

/// The f64 values of a backed-up cylinder.
const CYLINDER_VALUES: usize = 7;

/// Whether a cylinder face's record body stands at `at` after a pointer that held a
/// `mo3DCylinderBackedUpData_c`: seven finite f64 and u32 `0`.
fn cylinder_record_at(r: &Reader<'_>, at: usize) -> bool {
    r.st.sk.cylinder_3d()
        && (0..CYLINDER_VALUES).all(|i| r.pf64(at + 8 * i).is_ok_and(f64::is_finite))
        && r.zeros(at + 8 * CYLINDER_VALUES, 4)
}

/// `mo3DCylinderBackedUpData_c`: a cylinder as seven f64.
pub(crate) fn cylinderbackup(r: &mut Reader<'_>) -> Res<V> {
    let values = f64s(r, CYLINDER_VALUES)?;
    r.st.sk.set_cylinder_3d(true);
    Ok(values)
}

/// `rhead`: the 64 bytes every sketch record starts with.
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
    let endpoints_first = !r.st.sk.cylinder_3d() && r.eq(r.p + 8, &F64_MINUS_ONE);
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

/// The zero bytes a record head reads after its f64, which a face record leaves to the list
/// trailer.
const FACE_RECORD_ZEROS: usize = 8;
/// The zero bytes of a sketch list's trailer after a face record.
const FACE_LIST_TRAILER: usize = 18;

/// The zero bytes after a bare style spline's two f64 `-1000` before its i32 `-1`.
const BARE_STYLE_LEAD: usize = 70;
/// The zero bytes after that i32 `-1`.
const BARE_STYLE_TAIL: usize = 36;

/// The bytes of the closing words (u16, u32, u32) of a spline with no control points, all zero.
const EMPTY_SPLINE_CLOSE: usize = 10;
/// The zero bytes before a spline's closing words when those words are not zero.
const EMPTY_SPLINE_CLOSE_LEAD: usize = 4;

/// The record mode word of a curve that writes a direction after its f64 `-1`.
const DIRECTED_MODE: u16 = 0x0210;
/// The zero bytes after that direction.
const DIRECTED_ZEROS: usize = 8;

/// `line`: a curve record.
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
    if reader.p >= FACE_RECORD_ZEROS
        && reader.zeros(
            reader.p - FACE_RECORD_ZEROS,
            FACE_RECORD_ZEROS + FACE_LIST_TRAILER - FACE_RECORD_ZEROS,
        )
        && okat(reader, reader.p + FACE_LIST_TRAILER - FACE_RECORD_ZEROS)?
    {
        // A face record ends with its f64: the list's trailer zero bytes and a dimension or
        // relation count follow.
        reader.p -= FACE_RECORD_ZEROS;
        value.set("face", V::Bool(true));
        return Ok(value);
    }
    if reader.zeros(reader.p, 4)
        && reader
            .pu32(reader.p + 4)
            .is_ok_and(|w| (1..16).contains(&w))
        && isattr(reader, reader.p + 8)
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
        && reader.eq(reader.p + 4, &F64_MINUS_ONE)
    {
        reader.skip(4);
    }
    let m1 = reader.f64()?;
    let fe4 = [
        0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff,
        0xff,
    ];
    let spline_follows = reader.eq(reader.p, &[2, 0, 0, 0])
        && isclass(
            reader,
            reader.p + 6,
            &["cptsSplineList_c", "modifSplineList_c"],
        )?;
    if m1 != -1.0
        && !spline_follows
        && !(reader.eq(reader.p, &[1, 0]) && reader.eq(reader.p + 6, &fe4))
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
    let conic = reader.eq(reader.p, &[0, 0]) && reader.eq(reader.p + 6, &PARABOLA_HANDLES);
    // A line's two point indices (u32) followed by i32 `-2` also open with u16 `2`.
    let spline = (second == 2 && !(reader.zeros(reader.p, 2) && reader.eq(reader.p + 6, &fe)))
        || (second <= 1
            && reader.eq(reader.p, &[0, 0])
            && isclass(
                reader,
                reader.p + 4,
                &["cptsSplineList_c", "modifSplineList_c"],
            )?);
    // A style spline with no control point list: u16 `0`, u16 `0xffff`, a null pointer, eight
    // bytes and two f64 `-1000`.
    let bare_style = second == 1
        && reader.eq(reader.p, &[0, 0, 0xff, 0xff])
        && reader.zeros(reader.p + 4, 2)
        && reader.pf64(reader.p + 14).is_ok_and(|v| v == -1000.0)
        && reader.pf64(reader.p + 22).is_ok_and(|v| v == -1000.0);
    if second == 1
        && !reader.eq(reader.p + 4, &fe)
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
        let at = reader.p + 2;
        if reader.eq(reader.p, &[0, 0])
            && reader.eq(at, &[0, 0])
            && reader.eq(at + 4, &[0, 0, 1, 0])
            && isattr(reader, at + 16)
        {
            reader.skip(2);
            value.set("c", V::Int(0));
            value.set("d", V::Int(0));
            value.set("id", V::Int(0));
            return Ok(value);
        }
    } else if second == 0xffff
        && reader.eq(reader.p, &[0xff, 0xff])
        && !reader.eq(reader.p + 4, &fe)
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
            let class = reader.u16()?;
            let distance = reader.u32()?;
            let id = reader.u32()?;
            value.set("c", V::from(class));
            value.set("d", V::from(distance));
            value.set("id", V::from(id));
            return Ok(value);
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
            && reader.pu32(reader.p + 4)? == 0
            && (2..=3).contains(&reader.pu32(reader.p + 8)?)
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
            let mut stop = reader.p;
            while stop < reader.p + 64 && stop < reader.len() && reader.byte(stop)? == 0 {
                stop += 1;
            }
            let mut hasbody = false;
            if stop + 12 <= reader.len() && reader.eq(stop, &[1, 0]) && reader.eq(stop + 2, &[0]) {
                let first = reader.pu32(stop + 3)?;
                let second = reader.pu32(stop + 8)?;
                hasbody = reader.eq(stop + 7, &[0]) && first.checked_sub(5) == Some(second);
            }
            if hasbody {
                reader.skip(stop - reader.p);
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
                && reader.eq(at + 8, &[1, 0])
                && reader.zeros(at + 18, SPLINE_TOLERANCE_BODY_ZEROS)
                && reader.eq(at + 18 + SPLINE_TOLERANCE_BODY_ZEROS, &[1, 0])
                && super::feature::isblob(reader, at + 20 + SPLINE_TOLERANCE_BODY_ZEROS)?
            {
                // A tolerance, then zero bytes, u16 `1` and the compressed
                // body.
                let tolerance = reader.pf64(at + 10)?;
                reader.p = at + 20 + SPLINE_TOLERANCE_BODY_ZEROS;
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
                    && reader.eq(at + lead, &[1, 0])
                    && reader.zeros(at + lead + 10, SPLINE_TOLERANCE_ZEROS)
            }) {
                // Zero bytes, u16 `1`, a tolerance and zero bytes in place of
                // the body.
                let tolerance = reader.pf64(at + lead + 2)?;
                reader.p = at + lead + 10 + SPLINE_TOLERANCE_ZEROS;
                value.set(
                    "spline",
                    V::List(vec![V::from("tolerance"), V::from(tolerance)]),
                );
            } else {
                reader.p = at;
                value.set("spline", V::List(vec![V::from("bodyless")]));
            }
            let class = reader.u16()?;
            let distance = reader.u32()?;
            let id = reader.u32()?;
            value.set("c", V::from(class));
            value.set("d", V::from(distance));
            value.set("id", V::from(id));
            return Ok(value);
        }
        if reader.eq(reader.p, &SPLINE_UNWEIGHTED_HEAD)
            && reader.zeros(
                reader.p + SPLINE_UNWEIGHTED_HEAD.len(),
                SPLINE_UNWEIGHTED_ZEROS,
            )
        {
            // No weights: u32 `0`, i32 `-1`, u32 `0`, u32 `1` and zero bytes.
            reader.skip(SPLINE_UNWEIGHTED_HEAD.len() + SPLINE_UNWEIGHTED_ZEROS);
            value.set("spline", V::List(vec![V::from("unweighted")]));
            let class = reader.u16()?;
            let distance = reader.u32()?;
            let id = reader.u32()?;
            value.set("c", V::from(class));
            value.set("d", V::from(distance));
            value.set("id", V::from(id));
            return Ok(value);
        }
        if let Some(fit) = fit_point_tail(reader)? {
            value.set("fit", fit);
            let class = reader.u16()?;
            let distance = reader.u32()?;
            let id = reader.u32()?;
            value.set("c", V::from(class));
            value.set("d", V::from(distance));
            value.set("id", V::from(id));
            return Ok(value);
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
            && isattr(reader, reader.p + EMPTY_SPLINE_CLOSE + 4)
        {
            Some(0)
        } else if nc == 0
            && reader.zeros(reader.p, EMPTY_SPLINE_CLOSE_LEAD)
            && isattr(
                reader,
                reader.p + EMPTY_SPLINE_CLOSE_LEAD + EMPTY_SPLINE_CLOSE,
            )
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
            let class = reader.u16()?;
            let distance = reader.u32()?;
            let id = reader.u32()?;
            value.set("c", V::from(class));
            value.set("d", V::from(distance));
            value.set("id", V::from(id));
            return Ok(value);
        }
        reader.expect_zeros(8, "spline 8 zero")?;
        let sf = reader.u16()?;
        reader.f64()?;
        if sf != 0 {
            reader.f64()?;
        }
        if reader.zeros(reader.p, SPLINE_BODY_LEAD)
            && reader.eq(reader.p + SPLINE_BODY_LEAD, &[1, 0])
            && super::feature::isblob(reader, reader.p + SPLINE_BODY_LEAD + 2)?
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
        let class = reader.u16()?;
        let distance = reader.u32()?;
        let id = reader.u32()?;
        value.set("c", V::from(class));
        value.set("d", V::from(distance));
        value.set("id", V::from(id));
        return Ok(value);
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
    } else if reader.eq(reader.p, &[0, 0]) && reader.eq(reader.p + 6, &PARABOLA_HANDLES) {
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
    let class = reader.u16()?;
    let distance = reader.u32()?;
    let id = reader.u32()?;
    value.set("c", V::from(class));
    value.set("d", V::from(distance));
    value.set("id", V::from(id));
    Ok(value)
}

/// `record`: a sketch entity record.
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
    if r.st.sk.three_d() && isattr(r, r.p + THREE_D_RECORD_BODY + 4) {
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
        let extended = r.zeros(r.p + THREE_D_RECORD_TAIL, THREE_D_EXTENSION_ZEROS)
            && r.pu32(r.p + THREE_D_RECORD_TAIL + THREE_D_EXTENSION_ZEROS)
                .is_ok_and(|w| (1..=THREE_D_EXTENSION_WORD_MAX).contains(&w))
            && isattr(r, r.p + THREE_D_RECORD_TAIL + THREE_D_EXTENSION + 4);
        if isattr(r, r.p + THREE_D_RECORD_TAIL) || extended {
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
    if r.zeros(r.p, 12) && (1..16).contains(&r.pu32(r.p + 12)?) && isattr(r, r.p + 16) {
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

/// The zero-byte counts after a 3D sketch's record list: 30 or 32.
const THREE_D_LIST_TRAILERS: [usize; 2] = [30, 32];
/// The bytes from a 3D sketch record's u16 `a` to its identifier.
const THREE_D_RECORD_BODY: usize = 72;
/// The bytes of a 3D sketch record after its three handle slots, up to
/// and including its identifier.
const THREE_D_RECORD_TAIL: usize = 66;
/// The bytes of a 3D sketch record's extension after its identifier.
const THREE_D_EXTENSION: usize = 24;
/// The zero bytes that open that extension.
const THREE_D_EXTENSION_ZEROS: usize = 14;
/// The largest u32 after those zero bytes.
const THREE_D_EXTENSION_WORD_MAX: u32 = 16;
/// Whether a curve record's value has an `ell` entry.
fn has_ell(v: &V) -> bool {
    matches!(v, V::Map(map) if map.contains_key("ell"))
}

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
    for &zeros in order {
        if reader.zeros(reader.p, zeros) && okat(reader, reader.p + zeros)? {
            return Ok(zeros);
        }
    }
    Err(bad(format!("sketch list trailer at +{}", reader.p)))
}

/// `okat` (inside `sketch`).
fn okat(r: &Reader<'_>, q: usize) -> Res<bool> {
    let nd = r.pu16(q)?;
    if nd != 0 {
        let w = r.pu16(q + 2)?;
        // A dimension, or a relation (eight zero bytes and i32 `-1`).
        return Ok(tagword(w) || (r.zeros(q + 2, 8) && r.ffs(q + 10, 4)));
    }
    Ok(r.zeros(q + 2, 4))
}

/// `isdim` (inside `sketch`).
fn isdim(r: &Reader<'_>, q: usize) -> Res<bool> {
    Ok(class_name_at(r, q)?
        .is_some_and(|nm| nm.starts_with("sg") && (nm.ends_with("Dist") || nm.ends_with("Dim"))))
}

/// `ishandle` (inside `sketch`).
fn ishandle(r: &Reader<'_>) -> Res<bool> {
    let w = r.pu16(r.p)?;
    if w == 0xffff {
        let l = usize::from(r.pu16(r.p + 4)?);
        return Ok(r.slice(r.p + 6, l).ends_with(b"Handle"));
    }
    Ok(r.tagged_class_at(r.p)
        .is_some_and(|c| c.ends_with("Handle")))
}

/// A relation entry of `sketch`, by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rel {
    Core,
    Obj,
    Polygon,
    Pattern,
}

/// The most zero bytes a relation can write after its eight leading zero
/// bytes.
const RELATION_EXTRA_ZEROS: usize = 8;

/// `core` (inside `sketch`): one relation.
fn core(r: &mut Reader<'_>, gi: usize) -> Res<(usize, Rel)> {
    r.expect_zeros(8, &format!("relation zeros (group {gi})"))?;
    let mut extra = 0;
    while extra < RELATION_EXTRA_ZEROS && r.zeros(r.p + extra, 1) {
        extra += 1;
    }
    if extra != 0 && r.ffs(r.p + extra, 4) {
        r.skip(extra);
    }
    if r.u32()? != 0xffff_ffff {
        return Err(bad("relation -1"));
    }
    let ver = ver_or(r, 0);
    if before_named_string(r) {
        // Before 10000 the zero run is 14 bytes, no flag word leads the type, and the u16 before
        // the last word is a u32.
        r.expect_zeros(relation_head::ZEROS_VALUE.len(), "relation 14 zero")?;
        r.u32()?;
        r.u32()?;
        r.u32()?;
        r.u32()?;
    } else {
        let l = if ver >= 18000 { 17 } else { 16 };
        let flagged = l == 17 && r.zeros(r.p, l - 3) && r.byte(r.p + l - 3)? == 1;
        if !(r.zeros(r.p, l - 2) || flagged)
            || !(r.eq(r.p + l - 2, &[0, 0]) || r.eq(r.p + l - 2, &[1, 0]))
        {
            return Err(bad("relation 16 zero"));
        }
        r.skip(l);
        r.u32()?;
        r.u32()?;
        r.u16()?;
        r.u32()?;
    }
    let mut ops = 0;
    while ishandle(r)? {
        r.ptr(None)?;
        ops += 1;
    }
    let small = |at: usize| r.pu16(at).is_ok_and(|w| w <= HELPER_WORD_MAX);
    let helper_lead = [0, 2].into_iter().find(|&lead| {
        r.zeros(r.p, lead)
            && small(r.p + lead)
            && small(r.p + lead + 2)
            && isclass(r, r.p + lead + 4, &["suObArray"]).unwrap_or(false)
    });
    if let Some(lead) = helper_lead {
        // Helper data after the operands (a spline's dimension): an optional u16 `0`, two small
        // u16 and a suObArray (a sgDimEntityHelpData_c and a null, in either order).
        r.skip(lead + 4);
        r.ptr(None)?;
        if r.pu16(r.p).is_ok_and(|w| w <= HELPER_WORD_MAX)
            && r.pu16(r.p + 2).is_ok_and(|w| w <= HELPER_WORD_MAX)
            && isclass(r, r.p + 4, &["sgDimEntityHelpData_c"])?
        {
            // A second helper: two small u16 (the first can be `0`) and a sgDimEntityHelpData_c
            // written directly.
            r.skip(4);
            r.ptr(None)?;
        }
    }
    if (r.zeros(r.p, 6)
        || (r.zeros(r.p, 4) && helper_word(r, r.p + 4))
        || (0..4).all(|i| r.pu16(r.p + 2 * i).is_ok_and(|w| w <= HELPER_WORD_MAX)))
        && r.ffs(r.p + 8, 8)
        && r.zeros(r.p + 16, 24)
    {
        r.skip(40);
        if ver >= 19000 && r.ffs(r.p, 4) {
            r.skip(4);
        }
    } else if r.ffs(r.p, 8) && r.zeros(r.p + 8, 24) {
        // After a surface operand's helper data: the eight `ff` bytes and 24 zero bytes only.
        r.skip(32);
    } else if ops == 3 {
        r.expect_zeros(6, "relation 3-operand 6 zero")?;
    }
    Ok((gi, Rel::Core))
}

/// The largest u16 in a spline relation's helper word.
const HELPER_WORD_MAX: u16 = 16;

/// Whether a spline relation's helper word (two non-zero small u16) stands
/// at `at`.
pub(crate) fn helper_word(r: &Reader<'_>, at: usize) -> bool {
    let small = |k: u16| (1..=HELPER_WORD_MAX).contains(&k);
    r.pu16(at).is_ok_and(small) && r.pu16(at + 2).is_ok_and(small)
}

/// `h` (inside `polygon`).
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

/// `polygon` (inside `sketch`).
pub(crate) fn polygon(r: &mut Reader<'_>, gi: usize) -> Res<(usize, Rel)> {
    r.u32()?;
    r.u32()?;
    r.skip(10);
    r.u16()?;
    r.u16()?;
    for _ in 0..3 {
        r.f64()?;
    }
    polygon_h(r)?;
    polygon_h(r)?;
    r.u16()?;
    polygon_h(r)?;
    r.u32()?;
    let last = polygon_h(r)?;
    if is_placeholder(&last) && r.eq(r.p, &[0, 0]) {
        r.skip(2);
    } else {
        r.expect_bytes(&[1, 0], "polygon u16 1")?;
    }
    r.expect_zeros(4, "polygon u32 0")?;
    let w = r.pu16(r.p)?;
    if tagword(w) {
        let d = r.ptr(None)?;
        if !d.obj_class().is_some_and(|c| c.ends_with("PattCntDim")) {
            return Err(bad("pattern: not a count dimension"));
        }
        return Ok((gi, Rel::Pattern));
    }
    r.expect_bytes(&[0, 0], "polygon u16 0")?;
    Ok((gi, Rel::Polygon))
}

/// `linpatt` (inside `sketch`).
/// The bytes before a linear pattern's directions at the reader's position: u32 `1` (or u16
/// `1` twice), or u16 `0` and u32 `1`, then the first direction's object.
fn pattern_directions_lead(r: &Reader<'_>) -> Option<usize> {
    if (r.eq(r.p, &[1, 0, 0, 0]) || r.eq(r.p, &[1, 0, 1, 0])) && objat(r, r.p + 4) {
        return Some(4);
    }
    (r.zeros(r.p, 2) && r.eq(r.p + 2, &[1, 0, 0, 0]) && objat(r, r.p + 6)).then_some(6)
}

fn linpatt(r: &mut Reader<'_>, gi: usize) -> Res<(usize, Rel)> {
    r.u32()?;
    r.u32()?;
    r.skip(18);
    for _ in 0..3 {
        r.f64()?;
    }
    for _ in 0..2 {
        let h = r.ptr(None)?;
        if is_placeholder(&h) {
            r.expect_zeros(4, "linear pattern u32 0")?;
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
            let mut z = 0;
            while r.byte(r.p + z)? == 0 && z < 120 {
                z += 1;
            }
            let window = r.slice(r.p + z, 60);
            if window.windows(4).any(|w| w == [0xc7, 0xcf, 0xff, 0xff]) {
                refblock(r)?;
            }
            if r.zeros(r.p, 8) && !r.zeros(r.p + 8, 8) {
                r.skip(8);
            } else {
                r.expect_zeros(4, "pattern direction u32 0")?;
            }
            for _ in 0..7 {
                r.f64()?;
            }
            if r.eq(r.p, &[0, 0, 1, 0]) && isclass(r, r.p + 4, &["moContextChainComponent_c"])? {
                // An in-context direction: zero values, the context component
                // and its handle block, then the direction's values.
                refblock(r)?;
                if r.zeros(r.p, 8) && !r.zeros(r.p + 8, 8) {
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
                && isclass(
                    r,
                    r.p + 1,
                    &["moLineRef_w", "moSketchExtRef_w", "moEdgeRef_w"],
                )?
            {
                r.skip(1);
                continue;
            }
            break;
        }
        let zz = [7_usize, 3, 1]
            .into_iter()
            .find(|&z| r.zeros(r.p, z) && objat(r, r.p + z));
        if let Some(zz) = zz {
            r.skip(zz);
        } else if r.zeros(r.p, 3) && r.eq(r.p + 11, &[1, 0]) {
            // One zero byte, then a null count dimension, the spacing and u16 1.
            r.skip(1);
        } else {
            return Err(bad(format!(
                "pattern direction: no zero run to skip at +{}",
                r.p
            )));
        }
    } else if r.slice(r.p, 4).iter().all(|&flag| flag <= 1) && r.zeros(r.p + 4, 4) {
        // Flag bytes and u32 `0`.
        r.skip(8);
    } else {
        r.expect_zeros(8, "linear pattern 8 zero")?;
    }
    let x = r.ptr(None)?;
    if !(x.is_null() || x.obj_class().is_some_and(|c| c.ends_with("PattCntDim"))) {
        return Err(bad("linear pattern: not a count dimension"));
    }
    r.f64()?;
    if !pattern_relations_follow(r) && r.u16()? > 1 {
        return Err(bad("linear pattern flag"));
    }
    Ok((gi, Rel::Pattern))
}

/// `islinpatt` (inside `sketch`).
fn islinpatt(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if reader.zeros(at, 8) {
        return Ok(false);
    }
    let n1 = reader.pu16(at + 14)?;
    let n2 = reader.pu16(at + 16)?;
    let first = reader.pu16(at + 18)?;
    let class = reader.pu16(at + 20)?;
    if (n1, n2) != (first, class) || n1 == 0 {
        return Ok(false);
    }
    let d0 = reader.pf64(at + 26)?;
    let d1 = reader.pf64(at + 34)?;
    let d2 = reader.pf64(at + 42)?;
    let span = d0 * d0 + d1 * d1 + d2 * d2;
    if (span - 1.0).abs() > UNIT_VECTOR_TOLERANCE {
        return Ok(false);
    }
    let word = reader.pu16(at + 50)?;
    Ok(tagword(word))
}

/// `ispoly` (inside `sketch`).
fn ispoly(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if reader.zeros(at, 8) {
        return Ok(false);
    }
    let mut count_ = reader.pu32(at + 4)?;
    if reader.ffs(at, 4) && count_ == 1 {
        count_ = u32::from(reader.pu16(at + 18)?);
    }
    // The u16 pair repeats a count, not always n (a circular pattern's: 3
    // with 8 instances, 15 with 30).
    let first = reader.pu16(at + 18)?;
    let second = reader.pu16(at + 20)?;
    let placeholder = reader.ffs(at, 4) && count_ == 0;
    if !((0 < count_ && count_ < 1000) || placeholder)
        || first != second
        || !(0 < first && first < 1000)
    {
        return Ok(false);
    }
    let word = reader.pu16(at + 46)?;
    Ok(tagword(word))
}

/// A chain list with no group count writes 14 zero bytes before its first
/// chain in a part of `swVersion` 10000 (EV-51).
const OFFSET_CHAIN_LEAD_ZEROS: usize = 14;
const OFFSET_CHAIN_MAX_IDS: u32 = 64;

/// The 14 zero bytes before the first chain, when a chain count follows them.
pub(crate) fn skip_offset_chain_lead(reader: &mut Reader<'_>) {
    if reader.zeros(reader.p, OFFSET_CHAIN_LEAD_ZEROS)
        && reader
            .pu32(reader.p + OFFSET_CHAIN_LEAD_ZEROS)
            .is_ok_and(|first| (1..=OFFSET_CHAIN_MAX_IDS).contains(&first))
    {
        reader.skip(OFFSET_CHAIN_LEAD_ZEROS);
    }
}

/// The bytes before the next sketch record after a text record: u32 `0`, a
/// u32, u16 `0` and two u32.
const TEXT_RECORD_GAP: usize = 18;

/// The largest u16 after u16 `0` in the twelve bytes before a sketch's next line record.
const LINE_LEAD_WORD_MAX: u8 = 4;
/// The most bytes of small values before a sketch's next line record.
const LINE_PREFIX_REACH: usize = 48;
/// The most bytes of small values before the first line record of a 3D sketch.
const THREE_D_LINE_PREFIX_REACH: usize = 64;
/// The fewest bytes of small words that can precede a list's first record.
const FIRST_RECORD_PREFIX: usize = 16;

/// The most relation groups a sketch writes after its dimensions.
const RELATION_GROUPS: usize = 16;

/// The most zero bytes that can precede a sketch's settings block.
const SETTINGS_ZERO_LEAD: usize = 32;

/// The bytes of a sketch's head before its first record: a u32 count, u16 `0`, a u16, u16 `0`
/// and a u32.
const SKETCH_HEAD: usize = 14;

/// Whether a u32 follows the record count of the sketch head at the read position.
fn worded_sketch_head(reader: &Reader<'_>) -> bool {
    !isattr(reader, reader.p + SKETCH_HEAD) && isattr(reader, reader.p + 4 + SKETCH_HEAD)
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

/// `sgSketch` (`sketch`).
pub(crate) fn sketch(reader: &mut Reader<'_>) -> Res<V> {
    reader.st.sk.set_pgmdone(false);
    let worded = worded_sketch_head(reader);
    let (big_n, big_k) = sketch_head(reader)?;
    for counted in 0..big_n {
        record(reader)?;
        if counted + 1 < big_n {
            skip_record_gap(reader)?;
        }
    }
    if !worded {
        reader.u32()?;
    }
    let mut lines: Vec<V> = Vec::new();
    loop {
        if isattr(reader, reader.p) {
            if listed_point_follows(reader)? {
                record(reader)?;
            } else {
                lines.push(line(reader)?);
            }
            continue;
        }
        if reader.eq(reader.p, &[0, 0])
            && reader.eq(reader.p + 4, &[0, 0])
            && reader.byte(reader.p + 7)? == 0
            && isattr(reader, reader.p + 16)
        {
            reader.pu16(reader.p + 2)?;
            reader.skip(4);
            continue;
        }
        if reader.eq(reader.p, &[0, 0])
            && reader.byte(reader.p + 2)? <= LINE_LEAD_WORD_MAX
            && reader.byte(reader.p + 3)? == 0
            && isattr(reader, reader.p + 12)
        {
            reader.pu32(reader.p + 4)?;
            reader.pu32(reader.p + 8)?;
            reader.skip(12);
            continue;
        }
        if reader.eq(reader.p, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0])
            && reader.eq(reader.p + 12, &[0, 0])
            && reader.eq(reader.p + 20, &[1, 0, 0, 0])
            && isattr(reader, reader.p + 24)
        {
            reader.pu32(reader.p + 16)?;
            reader.skip(24);
            continue;
        }
        if reader.eq(reader.p, &[0, 0]) && isattr(reader, reader.p + 2) {
            reader.skip(2);
            continue;
        }
        if reader.zeros(reader.p, 4)
            && (1..0x10000).contains(&reader.pu32(reader.p + 4)?)
            && reader.zeros(reader.p + 8, 2)
            && isattr(reader, reader.p + TEXT_RECORD_GAP)
        {
            reader.skip(TEXT_RECORD_GAP);
            continue;
        }
        let u = reader.pu32(reader.p)?;
        if 0 < u && u < 0x10000 && isattr(reader, reader.p + 4) {
            reader.skip(4);
            continue;
        }
        if u == 0
            && (1..0x10000).contains(&reader.pu32(reader.p + 4)?)
            && isattr(reader, reader.p + 8)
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
            isattr(reader, reader.p + gap)
                && (0..gap).step_by(2).all(|i| {
                    reader
                        .pu16(reader.p + i)
                        .is_ok_and(|w| w & 0x8000 == 0 || w == 0x8000)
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
    let mut ndims = 0_usize;
    for gi in 0..3 {
        let found_ = reader.u16()?;
        for i in 0..found_ {
            if !isdim(reader, reader.p)? {
                if reader.zeros(reader.p, 8) && reader.ffs(reader.p + 8, 4) {
                    core(reader, gi)?;
                    ndims += 1;
                    continue;
                }
                return Err(bad(format!(
                    "dimension group: not a dimension at +{}",
                    reader.p
                )));
            }
            reader.st.sk.set_dimlast(i + 1 == found_);
            let res = reader.ptr(None);
            reader.st.sk.set_dimlast(false);
            res?;
            ndims += 1;
        }
    }
    for gi in 0..RELATION_GROUPS {
        let word = reader.pu16(reader.p)?;
        if gi >= 1 && tagword(word) {
            break;
        }
        let found_ = reader.u16()?;
        for _ in 0..found_ {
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
                reader.ptr(None)?;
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
            rels.push(core(reader, gi)?);
        }
        if rels
            .iter()
            .any(|x_value| x_value.0 == gi && matches!(x_value.1, Rel::Polygon | Rel::Pattern))
        {
            let mask = reader.u16()?;
            if mask > 4096 {
                return Err(bad("polygon relation count"));
            }
            for _ in 0..mask {
                rels.push(core(reader, gi)?);
                reader.skip(20);
            }
        }
    }
    while reader.eq(reader.p, &[0, 0]) {
        reader.skip(2);
    }
    reader.ptr(None)?;
    tail_displays(reader)?;
    let at = reader.p + 10;
    if reader.zeros(reader.p, 8) && reader.eq(reader.p + 8, &[1, 0]) && at + 8 <= reader.len() {
        let class_ = usize::try_from(reader.pu32(at)?)
            .map_err(|_| bad("sketch table count exceeds address space"))?;
        if 0 < class_ && class_ < 256 && at + 4 * class_ + 8 <= reader.len() {
            let mut ok = true;
            for i in 0..class_ {
                let x_value = reader.pu32(at + 4 + 4 * i)?;
                if !(0 < x_value && x_value < 1_000_000) {
                    ok = false;
                }
            }
            let first = usize::try_from(reader.pu32(at + 4 + 4 * class_)?)
                .map_err(|_| bad("sketch table end exceeds address space"))?;
            if ok && (first == 0 || first == 1 || first == class_) {
                reader.skip(2);
            }
        }
    }
    if reader.p + 12 <= reader.len() && reader.zeros(reader.p, 4) && reader.pu16(reader.p + 4)? == 0
    {
        let n0 = reader.pu16(reader.p + 6)?;
        let class_ = reader.pu32(reader.p + 8)?;
        if 0 < n0 && n0 <= 256 && class_ > 0xffff {
            // The same 52-byte tail before a group header: n0 is the shifted n, and the group data's class
            // tag read as a chain count is not a count.
            reader.skip(2);
        }
    }
    if !reader.zeros(reader.p, 4)
        && reader.p >= 2
        && reader.zeros(reader.p - 2, 4)
        && reader
            .pu16(reader.p + 2)
            .is_ok_and(|n| (1..=FAV_SETTINGS_GROUPS).contains(&n))
        && reader
            .pf64(reader.p + 6)
            .is_ok_and(|v| v != 0.0 && v.abs() < GROUP_TOLERANCE_MAX)
    {
        // The last display object's tail ends two bytes earlier: u32 `0`, a group count and the
        // first group's tolerance stand there.
        reader.p -= 2;
    }
    reader.expect_zeros(4, "settings u32 0")?;
    let count_ = reader.u16()?;
    let mut found_ = u32::from(reader.u16()?);
    if count_ > 256 || found_ > 4096 {
        return Err(bad("in-context block counts"));
    }
    for g in 0..count_ {
        found_ = ingroup(reader, found_)?;
        if g + 1 == count_ && found_ != 0 && chains(reader)? != 0 {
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
        && handle_chain_at(reader, reader.p + 2)
    {
        // A u16 count of handle chains after the in-context groups.
        let n = reader.u16()?;
        handle_chains(reader, u32::from(n))?;
        after_chains = true;
    }
    let mut bent = false;
    if reader.st.sk.pgmdone() {
        reader.st.sk.set_pgmdone(false);
    } else if reader.eq(reader.p, &[2, 0]) && offset_chain_at(reader, reader.p + 2)? {
        // u16 `2` and a chain that carries offset profile data.
        reader.skip(2);
        chains(reader)?;
        reader.st.sk.set_pgmdone(false);
    } else {
        let mut after_bend = false;
        loop {
            let mut read = false;
            let counted = reader
                .pu16(reader.p + 2)
                .ok()
                .map(usize::from)
                .filter(|&n| (1..=SKETCH_FACE_WORD_COUNT_MAX).contains(&n));
            let lead = if after_bend && flagged_face_at(reader, reader.p) {
                Some((FLAGGED_FACE_LEAD, 4))
            } else if after_chains
                && (0..4).all(|i| {
                    reader
                        .pu32(reader.p + 4 * i)
                        .is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX)
                })
                && isclass(reader, reader.p + 16, &["moSingleFaceRef_w"])?
            {
                // Four small u32 and the face reference after handle chains.
                Some((0, 4))
            } else if after_bend
                && reader.zeros(reader.p, 4)
                && reader.pu32(reader.p + 4)? <= SKETCH_FACE_WORD_MAX
                && objat(reader, reader.p + 20)
            {
                // Four zero bytes after bend lines.
                Some((4, 4))
            } else if reader.zeros(reader.p, 2)
                && reader.pu32(reader.p + 2)? <= SKETCH_FACE_WORD_MAX
                && objat(reader, reader.p + 18)
            {
                Some((2, 4))
            } else {
                // u16 `0`, a u16 count and that many u32, or one more u32.
                counted
                    .and_then(|n| {
                        [n, n + 1].into_iter().find(|&k| {
                            reader.zeros(reader.p, 2) && objat(reader, reader.p + 4 + 4 * k)
                        })
                    })
                    .map(|k| (4, k))
            };
            after_bend = false;
            after_chains = false;
            if let Some((lead, words)) = lead {
                reader.skip(lead);
                for _ in 0..words {
                    reader.u32()?;
                }
                reader.ptr(None)?;
                while isclass(reader, reader.p, &["moConstSurfRef_w"])? {
                    // The surface body that holds the face.
                    reader.ptr(None)?;
                }
                read = true;
            }
            while isclass(reader, reader.p, &["bentRefArr"])? {
                // The bend references of a sheet-metal sketch before its settings.
                reader.ptr(None)?;
                bent = true;
                read = true;
            }
            if bent && ishandle(reader)? {
                bend_lines(reader)?;
                bent = false;
                after_bend = true;
                read = true;
            }
            if !read {
                break;
            }
        }
        if (!reader.eq(reader.p + 78, &[0xff, 0xfe, 0xff]) || reader.zeros(reader.p, 4))
            && !settings_zeros_behind(reader)
        {
            reader.expect_zeros(4, "settings u32 0 b")?;
        }
        let word = reader.pu16(reader.p + 4)?;
        if reader.eq(reader.p, &[0, 0, 2, 0])
            && (tagword(word) || isclass(reader, reader.p + 4, &["sgPGMProfileData_c"])?)
        {
            reader.skip(4);
            reader.ptr(Some(&["sgPGMProfileData_c"]))?;
        } else if let Some(at) = (0..PROFILE_DATA_REACH).find(|&k| {
            reader.eq(reader.p + k, &[2, 0])
                && isclass(reader, reader.p + k + 2, &["sgPGMProfileData_c"]).unwrap_or(false)
                && reader
                    .slice(reader.p, k)
                    .iter()
                    .filter(|&&b| b != 0)
                    .count()
                    <= PROFILE_DATA_VALUE_BYTES
        }) {
            // Zero bytes and a value before u16 `2` and the profile data.
            reader.skip(at + 2);
            reader.ptr(Some(&["sgPGMProfileData_c"]))?;
        }
    }
    // Face words with their face reference, bend references and bend lines after the profile data.
    let mut after_bend = false;
    loop {
        let leads: &[usize] = if after_bend { &[4, 2, 0] } else { &[2] };
        let face = if after_bend && flagged_face_at(reader, reader.p) {
            Some(FLAGGED_FACE_LEAD)
        } else {
            leads.iter().copied().find(|&lead| {
                reader.zeros(reader.p, lead)
                    && reader
                        .pu32(reader.p + lead)
                        .is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX)
                    && objat(reader, reader.p + lead + 16)
            })
        };
        if let Some(lead) = face {
            reader.skip(lead);
            for _ in 0..4 {
                reader.u32()?;
            }
            reader.ptr(None)?;
            while isclass(reader, reader.p, &["moConstSurfRef_w"])? {
                reader.ptr(None)?;
            }
            after_bend = false;
            continue;
        }
        if isclass(reader, reader.p, &["bentRefArr"])? {
            reader.ptr(None)?;
            bent = true;
            continue;
        }
        if bent && ishandle(reader)? {
            bend_lines(reader)?;
            bent = false;
            after_bend = true;
            continue;
        }
        break;
    }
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
        let n = usize::try_from(reader.pu32(reader.p + lead).ok()?).ok()?;
        let tail = reader.p + lead + 4 + 8 * n;
        let trail = SETTINGS_WORD_TRAILS
            .into_iter()
            .find(|&t| reader.zeros(tail, t) && objat(reader, tail + t))?;
        ((1..=SETTINGS_WORD_PAIRS).contains(&n) && reader.zeros(reader.p, lead))
            .then_some(tail + trail - reader.p)
    });
    if let Some(len) = words.filter(|_| !reader.zeros(reader.p, 24)) {
        // Zero bytes, a u32 count, that many pairs of u32 and zero bytes in place of the 24 zero
        // bytes.
        reader.skip(len);
    } else {
        reader.expect_zeros(24, "settings 24 zero")?;
    }
    let kind = region_tail(reader)?;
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

/// The zero bytes before a sketch tail's slot map: its next free key, its
/// count and the slots.
const SLOT_MAP_LEADS: [usize; 2] = [18, 16];

/// The zero bytes before a sketch tail's entry count.
const TAIL_ENTRY_LEAD: usize = 14;

/// The largest entry count and pair count in a sketch tail's entry list.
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
        if !(r.zeros(at, 8) && r.ffs(at + 8, 8) && r.zeros(at + 16, 4) && r.zeros(at + 28, 2)) {
            return None;
        }
        at = at.checked_add(30)?;
    }
    (r.pu32(at + 4).is_ok_and(|n| n != 0) && objat(r, at + 12)).then_some(at)
}

/// The largest next-free key of a sketch tail's slot map.
const SLOT_MAP_KEYS: u32 = 4096;

/// Whether a sketch tail's slot map stands where the reader holds: its next free key, its count
/// and the `sgSlot_c` object of its first entry, with no zero bytes before it.
fn slot_map_follows(reader: &Reader<'_>) -> bool {
    reader
        .pu32(reader.p)
        .is_ok_and(|nxt| 0 < nxt && nxt < SLOT_MAP_KEYS)
        && reader.pu32(reader.p + 4).is_ok_and(|cnt| 0 < cnt)
        && objat(reader, reader.p + 12)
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
/// The most nonzero bytes in the dimension's words before that run.
const RELATION_WORD_BYTES: usize = 8;

/// The end of a sketch that a relation's dimension (`moRelDimension_c`) holds: after its regions,
/// zero bytes and the dimension's words (a nonzero u32, eight zero bytes and four u32, which a
/// region's two u32 can take in part) stand before the two or three i32 `-12345` of the
/// dimension's handle, with no tail marker, compressed body or object. The sketch ends at the reader's
/// position.
fn relation_sketch_end(reader: &Reader<'_>) -> Option<usize> {
    if !reader
        .open
        .iter()
        .any(|(class, _)| &**class == "moRelDimension_c")
    {
        return None;
    }
    let run = reader.find(&M12345[..8], reader.p, reader.p + RELATION_WORDS_REACH)?;
    let words = reader.slice(reader.p, run - reader.p);
    let set = words.iter().filter(|&&byte| byte != 0).count();
    (set <= RELATION_WORD_BYTES
        && !words.windows(2).any(|pair| pair == [0xff, 0xff])
        && !(reader.p..run).any(|at| objat(reader, at)))
    .then_some(reader.p)
}

/// The most zero bytes between a point handle's point and the end of its stream.
const POINT_STREAM_END_ZEROS: usize = 8;

/// `sktail`: the end of a sketch, to its plane.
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
            let at = reader.p + lead;
            reader.zeros(reader.p, lead)
                && at + 14 <= reader.len()
                && reader.pu32(at + 4).is_ok_and(|cnt| cnt != 0)
                && objat(reader, at + 12)
        })
        .or_else(|| slot_map_follows(reader).then_some(0))
        .unwrap_or(SLOT_MAP_LEADS[0]);
    let lead = if entries_end.is_some() { 0 } else { lead };
    let at = reader.p + lead;
    if reader.zeros(reader.p, lead) && at + 14 <= reader.len() {
        let nxt = reader.pu32(at)?;
        let cnt = reader.pu32(at + 4)?;
        if 0 < cnt && cnt <= nxt && nxt < 4096 && objat(reader, at + 12) {
            reader.p = at + 8;
            for _ in 0..cnt {
                reader.u32()?;
                reader.ptr(Some(&["sgSlot_c"]))?;
            }
        } else if cnt == 0 && 0 < nxt && nxt < 4096 {
            // An empty slot map ends after its next free key and its count.
            reader.p = at + 8;
        }
    }
    let mut zeros_ = 0;
    while reader.p + zeros_ < reader.len() && reader.byte(reader.p + zeros_)? == 0 && zeros_ < 80 {
        zeros_ += 1;
    }
    let mut blk = false;
    if reader.p + zeros_ + 8 < reader.len() {
        let a2 = reader.pu32(reader.p + zeros_)?;
        let n2 = reader.pu32(reader.p + zeros_ + 4)?;
        if 0 < a2 && a2 < 64 && n2 > a2 && isclass(reader, reader.p + zeros_ + 8, &["sgBlock"])? {
            reader.skip(zeros_ + 4);
            let mut instances = 0;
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
            && reader.zeros(reader.p + zeros_ + 8, 4)
            && (reader.eq(reader.p + zeros_ + 12, &[3, 0, 0, 0])
                || reader.eq(reader.p + zeros_ + 12, &[7, 0, 0, 0]))
        {
            reader.skip(zeros_ + 8);
        } else if 0 < n2 && n2 <= a2 && a2 < 4096 && objat(reader, reader.p + zeros_ + 8) {
            reader.skip(zeros_ + 8);
            for _ in 0..n2 {
                reader.ptr(None)?;
            }
        }
    }
    let p0 = reader.p;
    loop {
        let marker = reader.eq(reader.p, &[3, 0, 0, 0]) || reader.eq(reader.p, &[7, 0, 0, 0]);
        if marker && reader.byte(reader.p + 4)? <= 1 {
            break;
        }
        if reader.byte(reader.p)? != 0 {
            if !blk {
                return Err(bad(format!("sketch tail at +{}", reader.p)));
            }
            reader.p = p0;
            break;
        }
        reader.p += 1;
    }
    let at_marker = (reader.eq(reader.p, &[3, 0, 0, 0]) || reader.eq(reader.p, &[7, 0, 0, 0]))
        && reader.byte(reader.p + 4)? <= 1;
    if blk && !at_marker && objat(reader, reader.p) {
        // The block list ends the tail: the next object follows it.
        return Ok(V::map([("plane", V::None)]));
    }
    if blk && !at_marker {
        // After a block list the references follow with no marker.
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
            let marked = class != 0
                && (GROUP_ID_BASE..=GROUP_ID_BASE + CONTOUR_GROUP_LIMIT)
                    .contains(&reader.pu32(reader.p)?);
            if !marked {
                reader.expect_zeros(4, "sketch tail u32 0 b")?;
            }
        }
    }
    let mv = reader.u32()?;
    if !(GROUP_ID_BASE..=GROUP_ID_BASE + CONTOUR_GROUP_LIMIT).contains(&mv) {
        return Err(bad("sketch tail 100000"));
    }
    if mv > GROUP_ID_BASE {
        let groups_ = reader.u16()?;
        let mut ids = Vec::new();
        if u32::from(groups_) != mv - GROUP_ID_BASE {
            return Err(bad("sketch tail group count"));
        }
        ids.extend(contour_groups(reader, groups_)?);
        ids.sort_unstable();
        if ids != (GROUP_ID_BASE..GROUP_ID_BASE + u32::from(groups_)).collect::<Vec<_>>() {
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

/// `sgExtEnt_c` (`extent`).
pub(crate) fn extent(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(None)?))
}

/// The identifier (i32 `-2`) of an empty group's chain entry that names no
/// sketch chain.
const PLACEHOLDER_CHAIN_ID: u32 = 0xffff_fffe;
/// The largest high u16 of the flag word after an empty group's offset tolerance.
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
        if r.pu32(at + 4 + 4 * i)? > u32::from(u16::MAX) {
            return Ok(false);
        }
    }
    Ok(chain_size_at(r, at + 8 + 4 * c + EMPTY_CHAIN_VALUES))
}

/// Whether an empty group's chain entry at `at` is three u32 (a non-zero
/// identifier, a flag `0` or `1` and a small value) ending at a group size
/// word followed by an object tag. The value can be i32 `-2` when the size word follows.
fn empty_chain_uncounted(r: &Reader<'_>, at: usize) -> Res<bool> {
    let value = r.pu32(at + 8)?;
    let sized = chain_size_at(r, at + 12 + EMPTY_CHAIN_VALUES);
    Ok(r.pu32(at)? != 0
        && r.pu32(at + 4)? <= 1
        && ((value < 256 && (sized || r.pu16(at + 12 + EMPTY_CHAIN_VALUES)? <= 1))
            || (value == PLACEHOLDER_CHAIN_ID && sized)))
}

/// Whether a group size word at `at` is followed by an object tag.
fn chain_size_at(r: &Reader<'_>, at: usize) -> bool {
    at + 4 <= r.len() && r.pu16(at + 2).is_ok_and(tagword)
}

/// The bytes before an entity group's two u32: six zero bytes, i32 `-1` and 17 zero bytes.
const ENTITY_GROUP_LEAD: usize = 27;
/// The chain identifier an entity group writes.
const ENTITY_GROUP_CHAIN: u32 = 0xfffe;
/// The most entity identifiers in that chain.
const ENTITY_GROUP_IDS: u16 = 64;
/// The zero bytes after those identifiers.
const ENTITY_GROUP_TAIL: usize = 4;

/// Where an entity group at the reader's position ends.
fn entity_group_end(r: &Reader<'_>) -> Option<usize> {
    let lead = r.zeros(r.p, 6) && r.ffs(r.p + 6, 4) && r.zeros(r.p + 10, 17);
    let chain = r.p + ENTITY_GROUP_LEAD + 10;
    if !lead || !r.zeros(chain - 2, 2) || r.pu32(chain).ok()? != ENTITY_GROUP_CHAIN {
        return None;
    }
    let n = r.pu16(chain + 4).ok()?;
    if !(1..=ENTITY_GROUP_IDS).contains(&n) {
        return None;
    }
    let tail = chain + 6 + 4 * usize::from(n);
    r.zeros(tail, ENTITY_GROUP_TAIL)
        .then_some(tail + ENTITY_GROUP_TAIL)
}

/// `ingroup`: one in-context group; returns the next group's size.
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
                && r.pu32(r.p + 4)? <= 1
                && r.pu32(r.p + 8)? < 256;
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
                let word_count = |at: usize| r.pu16(at + 48).is_ok_and(|v| v & 0x8000 == 0);
                if word_count(r.p + 4) || !word_count(r.p) {
                    r.u32()?;
                }
            }
            for _ in 0..6 {
                r.f64()?;
            }
            let v = r.u16()?;
            if v == 1 && r.pu16(r.p)? & 0x8000 == 0 {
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
        if r.zeros(r.p, 6) && r.eq(r.p + 6, &GROUP_END_HEAD) {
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
    if r.zeros(at, SHORT) && plain(at + SHORT) && (!r.zeros(at, LONG) || !plain(at + LONG)) {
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
    let framed = r.zeros(p + frame, sentinel - frame) || r.eq(p + frame, &SUPPORT_MINUS_ONE_FRAME);
    let versioned = isver(r, p + version) || (narrow && is_handle_block_version(r, p + version));
    if r.zeros(p, word)
        && framed
        && r.eq(p + sentinel, &M12345[..8])
        && r.zeros(p + reserved, version - reserved)
        && versioned
    {
        support_tail(r, p + end).map(|tail| end + tail)
    } else {
        None
    }
}

/// How far a support block's words can run before its -12345 run.
const SUPPORT_WORDS_REACH: usize = 40;
/// The largest of those words.
const SUPPORT_WORD_MAX: u32 = 0xff;

/// The largest u32 a support block writes among its twelve zero bytes.
const SUPPORT_BLOCK_WORD_MAX: u32 = 2;

/// The most identifiers a support's body selector lists.
const SUPPORT_SELECTOR_IDS: usize = 64;

/// The most zero bytes before the version that precedes a surface body support's selector.
const SUPPORT_VERSION_LEAD: usize = 16;
/// The zero bytes between that version and the selector.
const SUPPORT_VERSION_ZEROS: usize = 8;

/// `support`: after a face (1) or loop (2) support reference;
/// returns the compressed bodies.
pub(crate) fn support(r: &mut Reader<'_>, st: i64) -> Res<V> {
    if let Some(lead) = (0..=SUPPORT_VERSION_LEAD).find(|&k| {
        r.zeros(r.p, k)
            && isver(r, r.p + k)
            && r.zeros(r.p + k + 4, SUPPORT_VERSION_ZEROS)
            && body_handle_block(r, r.p + k + 4 + SUPPORT_VERSION_ZEROS).is_some()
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
                && r.ffs(r.p + 4 + 4 * n, 4)
                && r.zeros(r.p + 8 + 4 * n, 8)
        });
    if st == 1 && selector {
        // A body selector in place of the u16 gap.
        super::feature::body_selector(r)?;
    } else if st == 1 {
        r.expect_bytes(&[0, 0], "support gap")?;
    } else if r.eq(r.p, &[1, 0, 0, 0, 0, 0, 0, 0]) {
        // u32 `1` in place of u32 `2`.
        r.skip(8);
    } else if r.zeros(r.p, 8) && r.eq(r.p + 32, &M12345[..8]) {
        // u32 `0` in place of u32 `2` before a handle block with two i32 `-12345`.
        r.skip(8);
    } else {
        r.expect_bytes(&[2, 0, 0, 0, 0, 0, 0, 0], "support gap")?;
    }
    if r.eq(r.p, &[1, 0]) && isclass(r, r.p + 2, &["moContextChainComponent_c"])? {
        r.skip(2);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        if r.zeros(r.p, 12) && !r.ffs(r.p + 12, 4) {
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
            r.p += len;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        if r.zeros(r.p, 8)
            && r.eq(r.p + 12, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
            && r.eq(r.p + 24, &M12345[..8])
            && r.zeros(r.p + 32, 4)
            && handle_version(r, r.p + 36)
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
            && r.eq(r.p + 12, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0])
            && r.eq(r.p + 24, &m3())
        {
            r.skip(8);
            r.u32()?;
            r.skip(12);
            r.skip(12);
            r.expect_zeros(4, "")?;
            r.u32()?;
            if r.ffs(r.p + 12, 4) {
                r.expect_bytes(&zeros12_then(&[0xff; 4]), "support face -1")?;
            } else {
                r.expect_zeros(12, "support face 12 zero")?;
            }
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
            && r.zeros(q + 12, 12)
            && r.eq(q + 24, &M12345[..8])
            && r.zeros(q + 32, 4)
            && (isver(r, q + 36) || r.zeros(q + 36, 4))
            && r.zeros(q + 40, run)
        {
            r.p = q + 40 + run;
            if st == 1 {
                for _ in 0..4 {
                    r.f64()?;
                }
            }
            return blobs(r);
        }
        let vals = |r: &Reader<'_>, q: usize| {
            r.zeros(q + 8, 4) && (r.eq(q + 28, &m3()) || (r.zeros(q + 40, 4) && isver(r, q + 44)))
        };
        if !vals(r, r.p) && r.p >= 4 && r.zeros(r.p - 4, 4) && vals(r, r.p - 4) {
            r.p -= 4;
        }
        r.expect_zeros(4, "support null form")?;
        if r.u32()? > 1 {
            return Err(bad("support null form u32"));
        }
        r.expect_zeros(4, "")?;
        r.u32()?;
        if r.zeros(r.p, 4)
            && r.pu32(r.p + 4).is_ok_and(|w| w <= SUPPORT_BLOCK_WORD_MAX)
            && r.zeros(r.p + 8, 4)
        {
            // A small u32 in the middle of the twelve zero bytes.
            r.skip(12);
        } else if let Some(run) = (r.p + 12..=r.p + SUPPORT_WORDS_REACH)
            .step_by(2)
            .find(|&q| r.eq(q, &m3()))
            .filter(|&run| {
                (r.p..run).step_by(4).all(|q| {
                    r.pu32(q)
                        .is_ok_and(|w| w <= SUPPORT_WORD_MAX || q + 4 > run)
                }) && !r.zeros(r.p, 12)
            })
        {
            // Zero bytes and small u32 words up to the -12345 run.
            r.p = run;
        } else {
            r.expect_zeros(12, "support zero bytes")?;
        }
        if !r.eq(r.p, &m3()) && (!r.zeros(r.p + 12, 4) || !isver(r, r.p + 16)) {
            return Err(bad("support -12345"));
        }
        r.skip(12);
        r.expect_zeros(4, "")?;
        if isver(r, r.p) || (!r.zeros(r.p, 4) && r.zeros(r.p + 4, 12) && r.ffs(r.p + 16, 4)) {
            // The version, or another word in its place.
            r.skip(4);
        }
        if (st == 1 || (st == 2 && r.zeros(r.p, 16))) && r.zeros(r.p, 12) && !r.ffs(r.p + 12, 4) {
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

/// The most in-context groups a sketch's settings count.
const FAV_SETTINGS_GROUPS: u16 = 256;
/// The largest magnitude of an in-context group's offset tolerance.
const GROUP_TOLERANCE_MAX: f64 = 1.0;

/// The u16 `2` and u16 `1` that open a sketch's settings words after a
/// support-type-5 group.
const GROUP_END_HEAD: [u8; 4] = [2, 0, 1, 0];

/// The support type of a group on a reference curve.
const CURVE_SUPPORT: u32 = 6;

/// The words before a face support's line segment: u32 `4`, u32 `1` and
/// u32 `0`.
const SUPPORT_SEGMENT_HEAD: [u8; 12] = [4, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

/// The zero bytes after the version of a two-run support block.
const SUPPORT_RUN: usize = 12;
/// The zero bytes after the version of a two-run support block before
/// `swVersion` 12000.
const SUPPORT_SHORT_RUN: usize = 8;
/// The first `swVersion` whose two-run support block writes twelve zero bytes
/// after its version.
const SUPPORT_LONG_RUN_SINCE: u32 = 12_000;

/// `[blob(r) for i in range(r.u32())]`.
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

/// The offset of the group-end words from a chain without identifiers.
const CHAIN_GROUP_END: usize = 78;

/// The most handle chains, and the most handles in one chain.
const HANDLE_CHAINS_MAX: u32 = 256;
/// The u32 words between a handle chain's handles and its joint count.
const HANDLE_CHAIN_WORDS: usize = 3;
/// The zero bytes between a handle chain's last two u32 and its two f64 values.
const HANDLE_CHAIN_ZEROS: usize = 10;

/// Whether a handle chain stands at `at`: a u32 handle count and a handle.
fn handle_chain_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at)
        .is_ok_and(|n| (1..=HANDLE_CHAINS_MAX).contains(&n))
        && r.tagged_class_at(at + 4)
            .is_some_and(|c| c.ends_with("Handle"))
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

/// `chains`: chains, each followed by a u16; returns the last u16.
fn chains(r: &mut Reader<'_>) -> Res<u32> {
    loop {
        if let Some(gap) = empty_chain_entries(r) {
            r.skip(gap);
        }
        let c = if r.pu32(r.p)? != 0
            && r.pu32(r.p + 8)? <= 1
            && r.eq(r.p + CHAIN_GROUP_END, &GROUP_END_HEAD)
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
            r.p -= 4;
            fl = 0;
        }
        if fl == 0 && r.eq(r.p + 56, &[2, 0]) && isclass(r, r.p + 58, &["sgPGMProfileData_c"])? {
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
        if v == 1 && r.pu16(r.p)? & 0x8000 == 0 {
            continue;
        }
        if let Some(gap) = empty_chain_entries(r) {
            r.skip(gap);
            continue;
        }
        return Ok(u32::from(v));
    }
}

/// The bytes of an empty entry between a chain's closing u16 and a following chain that carries
/// offset profile data; all are zero.
const EMPTY_CHAIN_ENTRY: usize = 14;
/// The most empty entries before such a chain.
const EMPTY_CHAIN_ENTRIES_MAX: usize = 64;
/// The length of the empty 14-byte entries at the read position when a chain that carries offset
/// profile data follows them.
fn empty_chain_entries(r: &Reader<'_>) -> Option<usize> {
    (1..=EMPTY_CHAIN_ENTRIES_MAX)
        .map(|k| k * EMPTY_CHAIN_ENTRY)
        .find(|&z| r.zeros(r.p, z) && offset_chain_at(r, r.p + z).unwrap_or(false))
}

/// The most identifiers an offset chain lists.
const OFFSET_CHAIN_IDS: u32 = 64;

/// Whether a chain whose f64 values are followed by u16 `2` and an `sgPGMProfileData_c` starts at
/// `q`: a u32 count, that many identifiers, two u32 and seven f64.
fn offset_chain_at(r: &Reader<'_>, q: usize) -> Res<bool> {
    let c = r.pu32(q)?;
    if c == 0 || c > OFFSET_CHAIN_IDS {
        return Ok(false);
    }
    let values = q + 12 + 4 * usize::try_from(c).map_err(|_| bad("chain count"))?;
    Ok(r.eq(values + 56, &[2, 0]) && isclass(r, values + 58, &["sgPGMProfileData_c"])?)
}

/// `blob`: a compressed body; returns its decompressed bytes.
pub(crate) fn blob(r: &mut Reader<'_>) -> Res<V> {
    located_blob(r).map(|(_, data)| data)
}

/// A compressed body: where its u32 `B` starts, which is where its nested
/// stream starts, and its decompressed bytes.
fn located_blob(r: &mut Reader<'_>) -> Res<(usize, V)> {
    r.expect_bytes(&[0], "blob u8 0")?;
    let a = r.u32()?;
    r.expect_bytes(&[0], "blob u8 0 b")?;
    let stream = r.p;
    let b = r.u32()?;
    if i64::from(b) != i64::from(a) - 5 {
        return Err(bad("blob lengths"));
    }
    let q = r.p;
    let ul = r.pu32(q + 16)?;
    let cl = r.pu32(q + 20)?;
    let compressed = r.slice(
        q + 24,
        usize::try_from(cl).map_err(|_| bad("compressed length exceeds address space"))?,
    );
    let data = r.zlib_exact(compressed, ul)?;
    r.p = q + usize::try_from(b).map_err(|_| bad("blob length exceeds address space"))?;
    Ok((stream, V::Bytes(data)))
}

/// `iscomp`: a context or unit component at `q`.
fn iscomp(r: &Reader<'_>, q: usize) -> Res<bool> {
    let w = r.pu16(q)?;
    if w == 0xffff {
        let n = usize::from(r.pu16(q + 4)?);
        let name = r.slice(q + 6, n);
        return Ok(name == b"moContextChainComponent_c" || name == b"moUnitComponent_c");
    }
    Ok(r.tagged_class_at(q)
        .is_some_and(|c| &**c == "moContextChainComponent_c" || &**c == "moUnitComponent_c"))
}

/// Zero bytes after the version of a vertex projected into a sketch: 22, or 18
/// in a part of `swVersion` 10000 when the name follows (EV-50).
const VERTEX_BLOCK_TAIL: usize = 22;
const VERTEX_BLOCK_TAIL_SHORT: usize = 18;

/// The count of zero bytes that end the block at `at`.
pub(crate) fn vertex_block_tail(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if reader.zeros(at, VERTEX_BLOCK_TAIL) {
        Some(VERTEX_BLOCK_TAIL)
    } else if reader.zeros(at, VERTEX_BLOCK_TAIL_SHORT)
        && reader.eq(at + VERTEX_BLOCK_TAIL_SHORT, &[0xff, 0xfe, 0xff])
    {
        Some(VERTEX_BLOCK_TAIL_SHORT)
    } else {
        None
    }
}

/// `moSketchExtRef_w`, `moSingleFaceRef_w`, ... (`sketchextref`).
/// Where a mate selection's trailer starts after its entry ends at `at`:
/// past zero bytes and at most one version number, within
/// [`MATE_SELECTION_GAP`] bytes.
pub(crate) fn mate_selection_start(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let mut q = at;
    let mut version = false;
    let start_at = |q: usize| {
        let kind = reader
            .pu32(q + 6)
            .is_ok_and(|kind| kind <= super::ctx::MATE_SELECTION_KIND_MAX);
        (reader.eq(q, &[0, 0, 1, 0, 0, 0])
            && kind
            && (reader.eq(q + 14, &[1, 0]) || reader.zeros(q + 14, 8)))
            // u32 `3`, the kind, a u32, the identifier and a transform.
            || (reader.eq(q, &[0, 0, 3, 0, 0, 0])
                && kind
                && (reader.eq(q + 18, &[1, 0]) || reader.zeros(q + 18, 8)))
            // u32 `0` in place of u32 `1`, a non-zero identifier and a transform.
            || (reader.zeros(q, 6)
                && kind
                && reader.pu32(q + 10).is_ok_and(|id| id != 0)
                && reader.eq(q + 14, &[1, 0]))
    };
    while q <= at + MATE_SELECTION_GAP {
        if start_at(q) {
            return Some(q);
        }
        if !version && isver(reader, q) {
            version = true;
            q += 4;
        } else if reader.byte(q).ok()? == 0 {
            q += 1;
        } else {
            return None;
        }
    }
    None
}

/// How far a plane line reference's handle block can follow its entry.
const PLANE_LINE_REACH: usize = 160;
/// The bytes of that handle block: three i32 `-12345`, u32 `0`, the version, twelve zero bytes
/// and i32 `-1`.
const PLANE_LINE_HANDLE: usize = 36;
/// The f64 values of a line's box and point and normal before its transforms.
const LINE_FRAME_VALUES: usize = 10;
/// The most zero bytes after a line's transforms before the next object.
const LINE_FRAME_TAIL: usize = 32;
/// The f64 values a flagged line direction block writes after its direction.
const LINE_DIRECTION_FLAGGED_VALUES: usize = 6;

/// A line's direction block: a zero byte before the next object, or 21 bytes (the second a
/// flag byte), u16 `1`, six zero bytes, three f64 and, with the flag set, six more f64.
fn line_direction(r: &mut Reader<'_>) -> Res<V> {
    if r.zeros(r.p, 1) && objat(r, r.p + 1) {
        r.skip(1);
        return Ok(V::None);
    }
    let frame = 8 * LINE_FRAME_VALUES;
    let transform = 2 + 8 * 3;
    if r.zeros(r.p, frame + 2)
        && r.pf64(r.p + frame + transform).is_ok_and(|v| v == 1.0)
        && r.zeros(r.p + frame + transform + 8, 2)
        && r.pf64(r.p + frame + 2 * transform + 8)
            .is_ok_and(|v| v == 1.0)
    {
        // A box and a point and normal, two transforms (u16 `0`, three f64 and a scale f64 `1`),
        // an f64 and zero bytes before the next object.
        let mut values = Vec::new();
        for _ in 0..LINE_FRAME_VALUES {
            values.push(V::from(r.f64()?));
        }
        for _ in 0..2 {
            r.skip(2);
            for _ in 0..4 {
                values.push(V::from(r.f64()?));
            }
        }
        values.push(V::from(r.f64()?));
        let Some(z) = (0..=LINE_FRAME_TAIL).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z)) else {
            return Err(bad(format!("line frame tail at +{}", r.p)));
        };
        r.skip(z);
        return Ok(V::List(values));
    }
    let flagged = r.eq(r.p + 1, &[1]);
    if !r.zeros(r.p, 1) || !r.zeros(r.p + 2, 19) {
        return Err(bad(format!("line direction at +{}", r.p)));
    }
    r.skip(21);
    r.expect_bytes(&[1, 0], "line direction u16 1")?;
    r.expect_zeros(6, "line direction zero bytes")?;
    let count = 3 + if flagged {
        LINE_DIRECTION_FLAGGED_VALUES
    } else {
        0
    };
    let values = (0..count)
        .map(|_| r.f64().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    Ok(V::List(values))
}

/// The most zero bytes between a sketch entity line's geometry and its name.
const LINE_NAME_LEAD: usize = 8;
/// How far a sketch extent's face reference can run to its handle block.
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
    let points = r.p + CSEH_SLOT_POINTS;
    if r.st.mate
        && r.zeros(r.p, 12)
        && r.ffs(r.p + 12, 4)
        && r.zeros(points - 1, 1)
        && r.zeros(points + 48, 4)
        && objat(r, points + 52)
    {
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
            // The slot's axis.
            n.set("axis", V::from(r.ptr(None)?));
        }
        n.set("words", V::List(words));
        return Ok(n);
    }
    let Some(next) = (r.p..r.p + CSEH_TRANSFORM_TAIL).find(|&q| objat(r, q)) else {
        return Err(bad(format!("cseh transform tail at +{}", r.p)));
    };
    n.set("words", V::List(words));
    n.set("tail", V::Bytes(r.slice(r.p, next - r.p).to_vec()));
    r.p = next;
    cseh_backed(r, &mut n)?;
    Ok(n)
}

/// Whether an entity's backed-up geometry (a `*BackedUpData_c` object) starts at `at`.
fn backed_geometry_at(r: &Reader<'_>, at: usize) -> bool {
    match r.tagged_class_at(at) {
        Some(class) => class.ends_with("BackedUpData_c"),
        None => {
            r.eq(at, &[0xff, 0xff])
                && r.pu16(at + 4).is_ok_and(|len| {
                    r.slice(at + 6, usize::from(len))
                        .ends_with(b"BackedUpData_c")
                })
        }
    }
}

/// The entity's backed-up geometry (a `*BackedUpData_c` object), zero bytes and its name, when
/// they follow a component sketch entity handle.
fn cseh_backed(r: &mut Reader<'_>, n: &mut V) -> Res<()> {
    if backed_geometry_at(r, r.p) {
        // The entity's backed-up geometry, zero bytes and its name.
        n.set("geometry", V::from(r.ptr(None)?));
        if let Some(z) = (0..CSEH_TRANSFORM_TAIL)
            .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
        {
            r.skip(z);
            n.set("name", V::Str(r.cstring()?));
        }
    }
    Ok(())
}

/// The most zero bytes between a sketch reference's version and its component transforms.
const EXT_TRANSFORMS_LEAD: usize = 128;

/// Whether a component sketch handle's transform tail stands at `at`: a zero byte, four u32, the
/// version and an object within [`CSEH_TRANSFORM_TAIL`] bytes.
fn handle_tail_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 1)
        && isver(r, at + 17)
        && (at + 21..at + 21 + CSEH_TRANSFORM_TAIL).any(|q| objat(r, q))
}

/// The bytes before an edge circle's values: eight `ff` bytes and six zero bytes.
const EDGE_CIRCLE_MARK: [u8; 14] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0,
];
/// An edge circle's values: its centre, its axis and its radius.
const EDGE_CIRCLE_VALUES: usize = 7;
/// How far after the component transforms an edge circle's handle block reaches.
const EDGE_CIRCLE_HANDLE_REACH: usize = 128;

/// The position of the eight `ff` bytes and six zero bytes that open an edge circle after its
/// handle block at `from`, when seven f64, a u32 flag `0` or `1` and u32 `0` follow and no object
/// stands before them.
pub(crate) fn edge_circle_mark(r: &Reader<'_>, from: usize) -> Option<usize> {
    let mark = r.find(&EDGE_CIRCLE_MARK, from, from + EDGE_CIRCLE_HANDLE_REACH)?;
    let flag_at = mark + EDGE_CIRCLE_MARK.len() + 8 * EDGE_CIRCLE_VALUES;
    ((from..mark).all(|q| !objat(r, q))
        && r.pu32(flag_at).is_ok_and(|flag| flag <= 1)
        && r.zeros(flag_at + 4, 4))
    .then_some(mark)
}

/// How far after a loft synchronization reference's edge its handle block reaches.
const SYNCH_EDGE_REACH: usize = 256;
/// The offset of the point in that handle block.
const SYNCH_EDGE_POINT_AT: usize = 24;
/// The offset of the ten values in that handle block.
const SYNCH_EDGE_VALUES_AT: usize = 92;
/// The values that end that handle block.
const SYNCH_EDGE_VALUES: usize = 10;
/// The length of that handle block.
const SYNCH_EDGE_HANDLE: usize = SYNCH_EDGE_VALUES_AT + 8 * SYNCH_EDGE_VALUES + 4;

/// Whether a loft synchronization reference's edge handle block stands at `at` before the next
/// object: two i32 `-12345`, u32 `0`, the version, eight zero bytes, a point, an f64, u32 `1`,
/// twelve zero bytes, f64 `1`, u16 `0`, u32 `1`, i32 `-1`, u16 `0`, ten f64 and u32 `0`.
fn synch_edge_handle_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &M12345[..8])
        && r.zeros(at + 8, 4)
        && isver(r, at + 12)
        && r.zeros(at + 16, 8)
        && (0..4).all(|i| {
            r.pf64(at + SYNCH_EDGE_POINT_AT + 8 * i)
                .is_ok_and(f64::is_finite)
        })
        && r.eq(at + 56, &[1, 0, 0, 0])
        && r.zeros(at + 60, 12)
        && r.pf64(at + 72).is_ok_and(|v| v == 1.0)
        && r.eq(at + 80, &[0, 0, 1, 0, 0, 0])
        && r.ffs(at + 86, 4)
        && r.zeros(at + 90, 2)
        && (0..SYNCH_EDGE_VALUES).all(|i| {
            r.pf64(at + SYNCH_EDGE_VALUES_AT + 8 * i)
                .is_ok_and(f64::is_finite)
        })
        && r.zeros(at + SYNCH_EDGE_HANDLE - 4, 4)
        && objat(r, at + SYNCH_EDGE_HANDLE)
}

/// How far a loft synchronization group's words and objects run before its handle block.
const SYNCH_GROUP_REACH: usize = 1024;
/// The offset of the four f64 (a point and a value, in either order) in a loft synchronization
/// group's handle block.
const SYNCH_GROUP_VALUES_AT: usize = 36;
/// Those f64 values.
const SYNCH_GROUP_VALUES: usize = 4;
/// The length of that handle block.
const SYNCH_GROUP_HANDLE: usize = 92;

/// The most zero bytes between a box-form handle block's box and its values.
const SYNCH_BOX_VALUES_LEAD: usize = 128;
/// The most values after that box.
const SYNCH_BOX_VALUES: usize = 16;

/// Where a loft synchronization group's box-form handle block at `at` ends: three i32 `-12345`,
/// u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes, f64 `1`, a flag byte,
/// eight `ff` bytes, six zero bytes, u32 `0` or `1`, i32 `-1`, u16 `0`, a box of four f64, zero
/// bytes and non-zero f64 values.
fn synch_group_box_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let head = at + 44;
    let box_at = head + 9 + 8 + 6 + 10;
    if !(r.eq(at, &M12345)
        && r.zeros(at + 12, 4)
        && isver(r, at + 16)
        && r.zeros(at + 20, 12)
        && r.ffs(at + 32, 4)
        && r.zeros(at + 36, 8)
        && r.pf64(head).is_ok_and(|v| v == 1.0)
        && r.byte(head + 8).is_ok_and(|flag| flag <= 1)
        && r.ffs(head + 9, 8)
        && r.zeros(head + 17, 6)
        && r.pu32(head + 23).is_ok_and(|w| w <= 1)
        && r.ffs(head + 27, 4)
        && r.zeros(head + 31, 2)
        && (0..4).all(|i| r.pf64(box_at + 8 * i).is_ok_and(f64::is_finite)))
    {
        return None;
    }
    let after = box_at + 32;
    let z = (0..=SYNCH_BOX_VALUES_LEAD).find(|&z| r.zeros(after, z) && !r.zeros(after + z, 1))?;
    let values = after + z;
    let n = (0..SYNCH_BOX_VALUES)
        .take_while(|&i| {
            r.pf64(values + 8 * i)
                .is_ok_and(|v| v.is_finite() && v != 0.0 && v.abs() < 1e6 && v.abs() > 1e-30)
        })
        .count();
    (n > 0).then_some(values + 8 * n)
}

/// Whether a loft synchronization reference's entity group handle block stands at `at` before
/// the next object: three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, four
/// f64 (a point and a value), u32 `1`, an identifier, eight zero bytes and f64 `1`.
fn synch_group_handle_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &M12345)
        && r.zeros(at + 12, 4)
        && isver(r, at + 16)
        && r.zeros(at + 20, 12)
        && r.ffs(at + 32, 4)
        && (0..SYNCH_GROUP_VALUES).all(|i| {
            r.pf64(at + SYNCH_GROUP_VALUES_AT + 8 * i)
                .is_ok_and(f64::is_finite)
        })
        && r.eq(at + 68, &[1, 0, 0, 0])
        && r.zeros(at + 76, 8)
        && r.pf64(at + 84).is_ok_and(|v| v == 1.0)
        && objat(r, at + SYNCH_GROUP_HANDLE)
}

/// Whether a sketch arc's circle stands at `at` after its parameter range: byte `0`, eight `ff`
/// bytes, six zero bytes, the circle's seven f64, a u32 flag `0` or `1` and u16 `0`.
fn arc_circle_at(r: &Reader<'_>, at: usize) -> bool {
    let flag_at = at + 1 + EDGE_CIRCLE_MARK.len() + 8 * EDGE_CIRCLE_VALUES;
    r.zeros(at, 1)
        && r.eq(at + 1, &EDGE_CIRCLE_MARK)
        && r.pu32(flag_at).is_ok_and(|flag| flag <= 1)
        && r.zeros(flag_at + 4, 2)
}

/// Whether a sketch arc's parameter range (two finite f64, not always increasing) stands at `at`
/// with the arc's circle after it.
fn arc_range_before_circle_at(r: &Reader<'_>, at: usize) -> bool {
    (0..2).all(|i| r.pf64(at + 8 * i).is_ok_and(f64::is_finite)) && arc_circle_at(r, at + 16)
}

/// How far a framed feature's next object can stand after a point handle's point.
const FRAMED_POINT_VALUES_REACH: usize = 1024;

/// Whether a point handle's point (three finite f64) at `at` is followed, in a framed feature's
/// block, by the feature's values and its next object within reach.
fn framed_values_after_point(r: &Reader<'_>, at: usize) -> bool {
    r.st.core.framed
        && (0..3).all(|i| r.pf64(at + 8 * i).is_ok_and(f64::is_finite))
        && super::feature::next_object_within(r, at + POINT_BYTES, FRAMED_POINT_VALUES_REACH)
            .ok()
            .flatten()
            .is_some()
}

/// Reads the sketch arc's circle that [`arc_circle_at`] finds: the circle and its flag.
fn arc_circle(r: &mut Reader<'_>) -> Res<(V, u32)> {
    r.skip(1 + EDGE_CIRCLE_MARK.len());
    let circle = f64s(r, EDGE_CIRCLE_VALUES)?;
    let flag = r.u32()?;
    r.skip(2);
    Ok((circle, flag))
}

/// The bytes from a vertex entry's end at `at` to its name: six zero bytes,
/// then a block whose offsets are: two i32 `-12345` at +20, u32 `0` at +28,
/// the version at +32 and zero bytes. A named block writes eighteen zero
/// bytes and the name at +54, and its version can be zero; an unnamed one
/// writes 22 zero bytes.
pub(crate) fn vertex_handle_len(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let blk = at + 6;
    let head =
        reader.zeros(at, 6) && reader.eq(blk + 20, &M12345[..8]) && reader.zeros(blk + 28, 4);
    let tail = vertex_block_tail(reader, blk + 36)?;
    let version =
        isver(reader, blk + 32) || (tail == VERTEX_BLOCK_TAIL_SHORT && reader.zeros(blk + 32, 4));
    (head && version).then_some(6 + 36 + tail)
}

/// How far a mate circle's edge body can follow its `moCompEdge_c` entry.
const EDGE_CIRCLE_GAP: usize = 512;

/// Whether a mate selection's head (u32 `1`, a small u32, an identifier and a
/// frame slot) starts at `at`.
fn selection_head(reader: &Reader<'_>, at: usize) -> bool {
    reader.eq(at, &[1, 0, 0, 0])
        && reader
            .pu32(at + 4)
            .is_ok_and(|kind| kind <= super::ctx::MATE_SELECTION_KIND_MAX)
        && (reader.eq(at + 12, &[1, 0]) || reader.zeros(at + 12, 8))
}

/// How far a mate selection's trailer can follow its entry.
const MATE_SELECTION_GAP: usize = 96;

/// How far after a sketch entity's face reference its handle block's
/// -12345 run can start.
const FACE_HANDLE_REACH: usize = 96;
/// The bytes from that run to the face's box: the run, u32 `0`, the version
/// and twelve zero bytes.
const FACE_BOX_LEAD: usize = 32;
/// The most zero bytes between a face handle block's identifier and the next object when no box
/// follows the block.
const FACE_BARE_TAIL_ZEROS: usize = 16;
/// The offset of an edge curve reference's f64 `1` from its handle block's -12345 run.
const CURVE_EDGE_SCALE_AT: usize = 32;
/// The offset of the version in an edge curve's handle block with three i32 -12345.
const CURVE_EDGE_LONG_VERSION_AT: usize = 16;
/// The offset of that block's f64 `1`.
const CURVE_EDGE_LONG_SCALE_AT: usize = 40;
/// The most zero bytes before a curve reference's handle block with its compressed body.
const CURVE_BODY_LEAD: usize = 128;
/// The offset of that block's identifier.
const CURVE_BODY_ID_AT: usize = 8;
/// The offset of that block's three i32 -12345.
const CURVE_BODY_RUN_AT: usize = 24;
/// The offset of that block's version.
const CURVE_BODY_VERSION_AT: usize = 40;
/// The offset of that block's f64 `1`.
const CURVE_BODY_SCALE_AT: usize = 64;
/// The offset of that block's flag byte `1`.
const CURVE_BODY_FLAG_AT: usize = 72;
/// The offset of the compressed body.
const CURVE_BODY_AT: usize = 73;

/// Where a curve reference's handle block with its compressed body starts after zero bytes at
/// `at`: u32 `1`, u32 `0`, an identifier, 12 zero bytes, three i32 -12345, u32 `0`, the version,
/// 20 zero bytes, f64 `1`, a byte `1` and the body.
fn curve_body_block_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    let block = at
        + (0..=CURVE_BODY_LEAD)
            .take_while(|&z| r.zeros(at + z, 1))
            .count();
    let ok = r.eq(block, &[1, 0, 0, 0])
        && r.zeros(block + 4, 4)
        && r.zeros(block + CURVE_BODY_ID_AT + 4, 12)
        && r.eq(block + CURVE_BODY_RUN_AT, &M12345)
        && r.zeros(block + CURVE_BODY_RUN_AT + M12345.len(), 4)
        && isver(r, block + CURVE_BODY_VERSION_AT)
        && r.zeros(block + CURVE_BODY_VERSION_AT + 4, 20)
        && r.pf64(block + CURVE_BODY_SCALE_AT).is_ok_and(|v| v == 1.0)
        && r.byte(block + CURVE_BODY_FLAG_AT).is_ok_and(|b| b == 1)
        && super::feature::isblob(r, block + CURVE_BODY_AT).unwrap_or(false);
    ok.then_some(block)
}
/// The zero bytes after that reference's two i32 `-1`.
const CURVE_EDGE_TAIL_ZEROS: usize = 6;
/// The zero bytes after the version of a face handle block with two i32 -12345.
const FACE_TWO_RUN_ZEROS: usize = 8;
/// The bytes from that block's run to the face's box: the run, u32 `0`, the version and those zero
/// bytes.
const FACE_TWO_RUN_BOX_LEAD: usize = 24;
/// The bytes from the box to the next object: four f64, u32 `0`, two u32 and
/// u16 `0`.
const FACE_BOX_TAIL: usize = 46;

/// The bytes between a sketch entity's face reference and its backed-up
/// geometry when no context chain stands there; the last six are i32 `-1`
/// and u16 `0`.
const FACE_ENTITY_BLOCK: usize = 64;

/// The most identifiers a surface body reference's handle block lists.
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
/// The shorter zero run after that u32 before the next object.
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
    let ids_end = at + 4 + 4 * usize::try_from(n).ok()?;
    let second = ids_end + 4 + BODY_HANDLE_ZEROS;
    let run = second + BODY_HANDLE_RUN_LEAD;
    let word = run + BODY_HANDLE_WORD_LEAD;
    (r.ffs(ids_end, 4)
        && r.zeros(ids_end + 4, BODY_HANDLE_ZEROS)
        && r.zeros(second + 4, 4)
        && r.ffs(second + 8, 4)
        && r.zeros(run - 4, 4)
        && r.eq(run, &m3())
        && r.zeros(run + 12, 4)
        && isver(r, run + 16)
        && r.zeros(run + 20, word - run - 20)
        && r.zeros(word + 4, 4))
    .then_some(second)
}

/// The offset of the -12345 run in an end point reference's handle block, from its u32 `1`.
const END_POINT_RUN_AT: usize = 24;

/// The bytes from the end of a converted face's component back to its handle tail.
const EXTENT_FACE_TAIL_BACK: usize = 2;
/// The zero bytes at the start of that handle tail.
const EXTENT_FACE_TAIL_ZEROS: usize = 12;
/// The offset of the tail's three i32 `-12345` from its start.
const EXTENT_FACE_TAIL_RUN: usize = 28;

/// Whether the handle tail of a converted face starts [`EXTENT_FACE_TAIL_BACK`] bytes before
/// `at`: zero bytes, then the three i32 `-12345` at their offset.
fn extent_face_tail_at(reader: &Reader<'_>, at: usize) -> bool {
    at.checked_sub(EXTENT_FACE_TAIL_BACK).is_some_and(|start| {
        reader.zeros(start, EXTENT_FACE_TAIL_ZEROS)
            && reader.eq(start + EXTENT_FACE_TAIL_RUN, &m3())
    })
}

/// Whether a handle block's three i32 `-12345`, u32 `0`, version and twelve zero bytes stand at
/// `at`.
pub(crate) fn three_sentinel_head_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at + sentinel_box::SENTINELS, &sentinel_box::SENTINELS_VALUE)
        && r.pu32(at + sentinel_box::ZERO)
            .is_ok_and(|zero| zero == sentinel_box::ZERO_VALUE)
        && isver(r, at + sentinel_box::VERSION)
        && r.zeros(
            at + sentinel_box::ZEROS,
            sentinel_box::BOX - sentinel_box::ZEROS,
        )
}

/// Where the parameter box of a sketch extent's face starts and ends, within
/// [`EXTENT_FACE_REACH`] bytes of `at`: a handle block of two i32 `-12345`, u32 `0`, the version
/// and eight zero bytes, or of three i32 `-12345`, u32 `0`, the version and twelve zero bytes,
/// stands before its four f64.
fn extent_face_box(r: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    (at..at + EXTENT_FACE_REACH).find_map(|q| {
        if three_sentinel_head_at(r, q) {
            return Some((q + sentinel_box::BOX, q + sentinel_box::LEN));
        }
        let version = q + 12;
        let values = q + EXTENT_FACE_VALUES_AT;
        let third = q.checked_sub(4).is_some_and(|at| r.eq(at, &M12345[..4]));
        (r.eq(q, &M12345[..8])
            && !third
            && r.zeros(q + 8, 4)
            && isver(r, version)
            && r.zeros(version + 4, values - version - 4))
        .then_some((values, values + 32))
    })
}

pub(crate) fn sketchextref(reader: &mut Reader<'_>) -> Res<V> {
    let me = reader
        .last_class()
        .map_or_else(String::new, |c| c.to_string());
    let in_extent =
        reader.trace.len() > 1 && &*reader.trace[reader.trace.len() - 2].class == "sgExtEnt_c";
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
        reader.p = at - EXTENT_FACE_TAIL_BACK;
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if !reader.st.mate
        && me == "moCylinderRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && bare_face_context_at(reader, at)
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
        && bare_face_context_at(reader, at)
    {
        // The in-context form: u16 `0`, u16 `1` and a context component (with the component
        // transforms and the face's handle block).
        let snapshot = reader.snapshot();
        reader.skip(4);
        let context = reader.ptr(None)?;
        let box_at = if reader.zeros(reader.p, 12)
            && in_context_face_body_at(reader, reader.p + 12, 1)
        {
            Some(reader.p + 12)
        } else {
            // Values and a version block between the context component and the box.
            (reader.p..reader.p + IN_CONTEXT_FACE_VALUES_REACH)
                .find(|&q| q >= 4 && reader.ffs(q - 4, 4) && in_context_face_body_at(reader, q, 4))
        };
        if let Some(box_at) = box_at {
            // Twelve zero bytes (or values up to i32 `-1`) and the face's box, then u32 `1`, a
            // compressed body of the face's feature and u16 `0`, two u32 and an optional solid
            // body after u16 `0`.
            let lead = V::Bytes(reader.slice(reader.p, box_at - reader.p).to_vec());
            reader.p = box_at;
            let frame = f64s(reader, 4)?;
            reader.skip(4);
            let body = blob(reader)?;
            reader.expect_zeros(2, "in-context face u16 0 after the body")?;
            let words = V::List(vec![V::from(reader.u32()?), V::from(reader.u32()?)]);
            let solid =
                if reader.zeros(reader.p, 2) && isclass(reader, reader.p + 2, &["moSolidRef_w"])? {
                    // u16 `0`, then the solid body with its body selector and handle block.
                    reader.skip(2);
                    let solid = reader.ptr(None)?;
                    super::feature::body_selector(reader)?;
                    super::endspec::up_to_body_handle(reader)?;
                    let context_lead = if bare_face_context_at(reader, reader.p) {
                        Some(4)
                    } else {
                        // The handle block can end with the form's u16 `0`.
                        (reader.p >= 2 && bare_face_context_at(reader, reader.p - 2)).then_some(2)
                    };
                    if let Some(lead) = context_lead {
                        // The body's own in-context form: its context component, zero bytes, u32 `1`
                        // and a compressed body, then words up to the next object.
                        reader.skip(lead);
                        reader.ptr(None)?;
                        if let Some(z) = (0..=IN_CONTEXT_BODY_LEAD).find(|&z| {
                            (reader.zeros(reader.p, z) || in_context_body_ffs_lead(reader, z))
                                && reader.eq(reader.p + z, &[1, 0, 0, 0])
                                && super::feature::isblob(reader, reader.p + z + 4).unwrap_or(false)
                        }) {
                            reader.skip(z + 4);
                            blob(reader)?;
                        }
                        if let Some(next) =
                            (reader.p..reader.p + IN_CONTEXT_TAIL_REACH).find(|&q| objat(reader, q))
                        {
                            reader.p = next;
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
        let from = if isver(reader, at) { at + 4 } else { at };
        let lead = (0..EXT_TRANSFORMS_LEAD)
            .take_while(|&z| reader.zeros(from + z, 1))
            .count();
        let start = from + lead;
        if super::feature::component_transform::component_transforms_at(reader, start)
            && super::feature::component_transform::component_transform_pair_end(reader, start)
                .is_some_and(|end| handle_tail_at(reader, end))
        {
            reader.p = start;
            let mut n = cseh_transforms(reader)?;
            n.set("entry", V::from(entry));
            return Ok(n);
        }
    }
    if !reader.st.mate
        && entry.is_obj()
        && isver(reader, at)
        && super::feature::component_transform::component_transforms_at(reader, at + 4)
    {
        // The version before the component transforms.
        reader.p = at + 4;
    }
    if (!reader.st.mate || (me == "moLineRef_w" && entry.obj_class() == Some("moCompFace_c")))
        && entry.is_obj()
        && super::feature::component_transform::component_transforms_at(reader, reader.p)
    {
        let handle_tail =
            super::feature::component_transform::component_transform_pair_end(reader, reader.p)
                .is_some_and(|end| handle_tail_at(reader, end));
        if handle_tail {
            // The entry's component transforms with a handle's tail, backed-up geometry and name.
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
            n.set(
                "handle",
                V::Bytes(reader.slice(reader.p, mark - reader.p).to_vec()),
            );
            reader.p = mark + EDGE_CIRCLE_MARK.len();
            let circle = f64s(reader, EDGE_CIRCLE_VALUES)?;
            let flag = reader.u32()?;
            reader.expect_zeros(4, "edge circle u32 0")?;
            n.set("entry", V::from(entry));
            n.set("circle", circle);
            n.set("flag", V::from(flag));
            return Ok(n);
        }
        // The entry's component transforms and face geometry.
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
            if let Some(z) = (0..=LINE_NAME_LEAD)
                .find(|&z| reader.zeros(words + 12, z) && reader.eq(words + 12 + z, &FFFEFF))
            {
                // The face's handle block, its parameter box (four f64), three u32 and the face's
                // name.
                reader.p = values;
                let bounds = f64s(reader, 4)?;
                let ids = (0..3)
                    .map(|_| reader.u32().map(V::from))
                    .collect::<Res<Vec<_>>>()?;
                reader.skip(z);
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
        if let Some(run) = (from..at + PLANE_LINE_REACH).find(|&q| {
            reader.eq(q, &M12345)
                && reader.zeros(q + 12, 4)
                && isver(reader, q + 16)
                && reader.zeros(q + 20, 12)
                && reader.ffs(q + 32, 4)
        }) {
            // Words, the handle block, the line's range and geometry and its direction block.
            let words = reader.slice(at, run.max(at) - at).to_vec();
            let from = reader.p;
            reader.p = run + PLANE_LINE_HANDLE;
            let range = f64s(reader, 2)?;
            let geometry = f64s(reader, 6)?;
            let end = reader.p;
            if entity_line {
                if let Some(z) = (0..=LINE_NAME_LEAD)
                    .find(|&z| reader.zeros(end, z) && reader.eq(end + z, &FFFEFF))
                {
                    // Zero bytes and the entity's name after its geometry.
                    reader.p = end + z;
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
                // A sketch entity's line can have another tail; its other forms follow.
                Err(_) => reader.p = from,
            }
        }
    }
    if me == "moLoftSynchRef_c" && eclass == Some("moCompEdge_c") {
        if let Some(run) = (at..at + SYNCH_EDGE_REACH)
            .take_while(|&q| !objat(reader, q))
            .find(|&q| synch_edge_handle_at(reader, q))
        {
            // Words, then the edge's handle block with its point, a value and ten values.
            let words = reader.slice(at, run - at).to_vec();
            reader.p = run + 12;
            let version = reader.u32()?;
            reader.p = run + SYNCH_EDGE_POINT_AT;
            let point = f64s(reader, 3)?;
            let value = reader.f64()?;
            reader.p = run + SYNCH_EDGE_VALUES_AT;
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
        while q < at + SYNCH_GROUP_REACH {
            if me == "moLoftSynchRef_c" && synch_group_handle_at(reader, q) {
                found = Some(q);
                break;
            }
            if let Some(end) = synch_group_box_end(reader, q) {
                // The handle block with the box form: its values end the reference; the owner's
                // block reads the words after them.
                let words = reader.slice(at, q - at).to_vec();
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
                    // Not a member: the group's other forms apply.
                    break;
                };
                members.push(V::from(member));
                q = reader.p;
            } else {
                q += 1;
            }
        }
        if found.is_none() {
            reader.restore(snapshot);
        }
        if let Some(run) = found {
            let words = reader.slice(at, run - at).to_vec();
            reader.p = run + 16;
            let version = reader.u32()?;
            reader.p = run + SYNCH_GROUP_VALUES_AT;
            let point = f64s(reader, SYNCH_GROUP_VALUES)?;
            reader.skip(4);
            let id = reader.u32()?;
            reader.p = run + SYNCH_GROUP_HANDLE;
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
        if let Some(run) = reader
            .find(&M12345[..8], at, at + FACE_HANDLE_REACH)
            .filter(|&run| {
                let scale = run + CURVE_EDGE_SCALE_AT;
                !reader.eq(run + 8, &M12345[..4])
                    && reader.zeros(run + 8, 4)
                    && reader.zeros(run + 16, scale - run - 16)
                    && reader.pf64(scale).is_ok_and(|v| v == 1.0)
                    && reader.byte(scale + 8).is_ok_and(|b| b <= 1)
                    && reader.ffs(scale + 9, 8)
                    && reader.zeros(scale + 17, CURVE_EDGE_TAIL_ZEROS)
                    && objat(reader, scale + 17 + CURVE_EDGE_TAIL_ZEROS)
            })
        {
            // The edge's handle block with two i32 -12345, zero bytes, f64 `1`, a flag byte, two
            // i32 `-1` and zero bytes before the next object.
            reader.p = run + 12;
            let version = reader.u32()?;
            reader.p = run + CURVE_EDGE_SCALE_AT;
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
    }
    if me == "moGeneralCurveRef_w" && eclass == Some("moCompEdge_c") {
        let reach = (at..at + FACE_HANDLE_REACH)
            .find(|&q| objat(reader, q))
            .unwrap_or(at + FACE_HANDLE_REACH);
        if let Some(run) = reader.find(&M12345, at, reach).filter(|&run| {
            let scale = run + CURVE_EDGE_LONG_SCALE_AT;
            reader.zeros(run + M12345.len(), 4)
                && isver(reader, run + CURVE_EDGE_LONG_VERSION_AT)
                && reader.zeros(
                    run + CURVE_EDGE_LONG_VERSION_AT + 4,
                    scale - run - CURVE_EDGE_LONG_VERSION_AT - 4,
                )
                && reader.pf64(scale).is_ok_and(|v| v == 1.0)
                && reader.byte(scale + 8).is_ok_and(|b| b <= 1)
                && reader.ffs(scale + 9, 8)
        }) {
            // The edge's handle block with three i32 -12345, u32 `0`, the version and zero bytes;
            // its owner reads the f64 `1` and what follows.
            let words = reader.slice(at, run - at).to_vec();
            reader.p = run + CURVE_EDGE_LONG_VERSION_AT;
            let version = reader.u32()?;
            reader.p = run + CURVE_EDGE_LONG_SCALE_AT;
            return Ok(V::map([
                ("entry", V::from(entry)),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
            ]));
        }
        if let Some(block) = curve_body_block_at(reader, at) {
            // Zero bytes, the edge's handle block with three i32 -12345, f64 `1`, a byte `1`, the
            // curve's compressed body, and two i32 `-1` and six zero bytes.
            reader.p = block + CURVE_BODY_ID_AT;
            let id = reader.u32()?;
            reader.p = block + CURVE_BODY_VERSION_AT;
            let version = reader.u32()?;
            reader.p = block + CURVE_BODY_AT;
            let body = blob(reader)?;
            if reader.ffs(reader.p, 8) && reader.zeros(reader.p + 8, CURVE_FLAG_TAIL_ZEROS) {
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
        let mut circle = Vec::new();
        for _ in 0..7 {
            circle.push(V::from(reader.f64()?));
        }
        reader.expect_bytes(&[1, 0, 0, 0], "mate circle u32 1")?;
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("circle", V::List(circle)),
        ]));
    }
    if me == "moCircleRef_w" && eclass == Some("moCompEdge_c") && !reader.st.mate {
        if let Some(run) = reader
            .find(&M12345, at, at + FACE_HANDLE_REACH + M12345.len())
            .filter(|&run| {
                three_sentinel_head_at(reader, run)
                    && arc_range_before_circle_at(reader, run + sentinel_box::BOX)
            })
        {
            // The edge's handle block with three i32 -12345, its parameter range and its circle.
            reader.p = run + sentinel_box::BOX;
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
            super::feature::isblob(reader, at + k).unwrap_or(false)
                && reader.eq(at + k + 10, &super::feature::BLOB_MARK)
        }) {
            reader.p = at + gap;
            blob(reader)?;
            reader.expect_bytes(&[0xff; 8], "mate edge circle ff")?;
            reader.expect_zeros(6, "mate edge circle zero bytes")?;
            let mut circle = Vec::new();
            for _ in 0..7 {
                circle.push(V::from(reader.f64()?));
            }
            let flag = reader.u32()?;
            if flag > 1 {
                return Err(bad("mate edge circle flag"));
            }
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
                ("circle", V::List(circle)),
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
        reader.p = start + 2;
        return super::ctx::mateselection(reader, &me, entry);
    }
    if eclass == Some("moCompSilhVertex_c")
        && (1..=16).contains(&reader.pu32(at)?)
        && (1..=8).contains(&reader.pu32(at + 20)?)
    {
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        reader.skip(4);
        if reader.zeros(reader.p, 4)
            && isclass(reader, reader.p + 4, &["moContextChainComponent_c"])?
        {
            reader.skip(4);
            reader.ptr(None)?;
            if reader.zeros(reader.p, 14) && objat(reader, reader.p + 14) {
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
            && !reader.eq(reader.p + 8, &M12345[..4])
            && reader.zeros(reader.p + 8, 4)
        {
            // Two i32 `-12345` in place of three.
            reader.skip(12);
        } else {
            let mut x_value = m3().to_vec();
            x_value.extend_from_slice(&[0; 4]);
            reader.expect_bytes(&x_value, "silhouette vertex -12345")?;
        }
        reader.u32()?;
        if reader.ffs(reader.p + 12, 4) {
            let mut y_value = zeros12_then(&[0xff; 4]);
            y_value.extend_from_slice(&[0, 0]);
            reader.expect_bytes(&y_value, "silhouette vertex -1")?;
        } else {
            reader.expect_zeros(14, "silhouette vertex zeros and u16 0")?;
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
    if eclass == Some("moCompSilhEdge_c") && (1..=16).contains(&reader.pu32(at)?) {
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        let mut zeros_ = 0;
        while reader.byte(reader.p + zeros_)? == 0 && zeros_ < 200 {
            zeros_ += 1;
        }
        reader.skip(zeros_);
        if reader.eq(reader.p + 16, &m3()) && !reader.eq(reader.p, &[1, 0, 0, 0]) {
            reader.skip(16);
            reader.skip(12);
            reader.expect_zeros(4, "silhouette u32 0")?;
            reader.u32()?;
            if reader.zeros(reader.p, SILHOUETTE_BARE_ZEROS)
                && reader.eq(reader.p + SILHOUETTE_BARE_ZEROS, &[0xff, 0xfe, 0xff])
            {
                // 22 zero bytes in place of the i32 `-1` and its zero bytes.
                reader.skip(SILHOUETTE_BARE_ZEROS);
            } else if reader.zeros(reader.p, 12)
                && reader.ffs(reader.p + 12, 4)
                && reader.zeros(reader.p + 16, 2)
                && objat(reader, reader.p + SILHOUETTE_OBJECT_TAIL)
            {
                // Two zero bytes after the i32 `-1`, then the backed-up geometry.
                reader.skip(SILHOUETTE_OBJECT_TAIL);
                let mut geometry = Vec::new();
                while reader
                    .tagged_class_at(reader.p)
                    .is_some_and(|c| c.ends_with("BackedUpData_c"))
                    || (reader.eq(reader.p, &[0xff, 0xff])
                        && isclass(
                            reader,
                            reader.p,
                            &[
                                "moArcBackedUpData_c",
                                "moLineBackedUpData_c",
                                "moPointBackedUpData_c",
                            ],
                        )?)
                {
                    geometry.push(V::from(reader.ptr(None)?));
                }
                let nm = if let Some(z) = (0..=SILHOUETTE_NAME_LEAD)
                    .find(|&z| reader.zeros(reader.p, z) && reader.eq(reader.p + z, &FFFEFF))
                {
                    reader.skip(z);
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
            } else {
                let mut x_value = zeros12_then(&[0xff; 4]);
                x_value.extend_from_slice(&[0; 10]);
                reader.expect_bytes(&x_value, "silhouette -1")?;
            }
            let nm = if reader.eq(reader.p, &[0xff, 0xfe, 0xff]) {
                V::Str(reader.cstring()?)
            } else {
                V::None
            };
            return Ok(V::List(vec![V::from(entry), V::List(first), nm]));
        }
        if let Some(end) = [50_usize, 54].into_iter().find(|&end| {
            reader.eq(reader.p + 16, &M12345[..8])
                && reader.zeros(reader.p + 24, 4)
                && reader.zeros(reader.p + 32, end - 32)
                && reader.eq(reader.p + end, &[0xff, 0xfe, 0xff])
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
        let fl = reader.u8()?;
        if fl > 1 {
            return Err(bad("silhouette flag"));
        }
        for _ in 0..if fl != 0 { 12 } else { 3 } {
            reader.f64()?;
        }
        if reader.f64()? != 1.0 {
            return Err(bad("silhouette scale"));
        }
        reader.expect_bytes(&[0], "silhouette u8 0")?;
        let kind = cseh_tail(reader, true)?;
        return Ok(V::List(vec![V::from(entry), V::List(first), kind]));
    }
    let mut zeros_ = 0;
    while reader.byte(at + zeros_)? == 0 && zeros_ < 80 {
        zeros_ += 1;
    }
    if me == "moEndPointRef_w"
        && zeros_ >= 2
        && reader.eq(at + zeros_, &[1, 0])
        && isclass(reader, at + zeros_ + 2, &["moContextChainComponent_c"])?
        && reader.byte(at + zeros_ - 1)? == 0
    {
        reader.p = at + zeros_ + 2;
        reader.ptr(None)?;
        reader.expect_zeros(12, "end point 12 zero")?;
        if reader.eq(reader.p, &[0xff, 0xff, 0xff, 0xff]) {
            reader.skip(4); // an i32 -1 before the point (1 part)
        }
        let pt = f64s(reader, 3)?;
        let fr = reader.f64()?;
        if !(0.0..=1.0).contains(&fr) {
            // The fraction along the edge lies in [0, 1].
            return Err(bad("end point fraction"));
        }
        reader.expect_bytes(&[0, 0], "end point u16 0")?;
        return Ok(V::List(vec![V::from(entry), pt]));
    }
    let block = at + zeros_;
    if me == "moEndPointRef_w"
        && zeros_ >= 2
        && reader.eq(block, &[1, 0, 0, 0, 0, 0, 0, 0])
        && reader.zeros(block + 12, 12)
        && reader.eq(block + END_POINT_RUN_AT, &m3())
        && reader.zeros(block + END_POINT_RUN_AT + 12, 4)
        && isver(reader, block + END_POINT_RUN_AT + 16)
        && reader.zeros(block + END_POINT_RUN_AT + 20, 12)
    {
        // The edge's handle block in place of a context chain; i32 `-1` can follow its twelve zero
        // bytes.
        reader.p = block + 8;
        let id = reader.u32()?;
        reader.p = block + END_POINT_RUN_AT + 16;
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
        && reader.eq(at + 62, &[1, 0])
        && reader.eq(at + 66 + 20, &m3())
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if reader.zeros(at, 64)
        && (iscomp(reader, at + 64)?
            || reader.eq(at + 66 + 20, &m3())
            || (reader.zeros(at + 66 + 32, 4) && isver(reader, at + 66 + 36))
            || (reader.eq(at + 66 + 20, &M12345[..8]) && handle_version(reader, at + 66 + 32))
            || (reader.eq(at + 66 + 20, &M12345[..8])
                && reader.zeros(at + 66 + 28, 4)
                && reader.zeros(at + 66 + 32, HANDLE_ZERO_VERSION_TAIL)
                && !reader.zeros(at + 66 + 32 + HANDLE_ZERO_VERSION_TAIL, 4))
            || (eclass == Some("moCompEdge_c") && named_zero_version_block(reader, at + 66))
            || (eclass == Some("moCompEdge_c") && named_words_block(reader, at + 66)))
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    // Before 10000 the handle block of a component with a name stands four bytes nearer.
    if before_named_string(reader)
        && reader.zeros(at, 64)
        && ((reader.eq(at + SHORT_BLOCK_PAIR_AT, &M12345[..8])
            && (is_handle_block_version(reader, at + SHORT_BLOCK_VERSION_AT)
                || (eclass == Some("moCompEdge_c")
                    && named_zero_version_block(
                        reader,
                        at + SHORT_BLOCK_PAIR_AT - named_handle::FIRST_SENTINEL,
                    ))))
            || (eclass == Some("moCompEdge_c")
                && named_words_block(reader, at + SHORT_BLOCK_PAIR_AT - two_word::FIRST_WORD)))
    {
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    if before_named_string(reader)
        && eclass == Some("moCompEdge_c")
        && reader.zeros(at, edge_lead_narrow::LEN)
        && isclass(
            reader,
            at + edge_lead_narrow::LEN,
            &["moContextChainComponent_c"],
        )?
    {
        // Before 10000 the second context component of an edge follows the narrow edge context
        // lead.
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(V::List(vec![V::from(entry), kind]));
    }
    let context_lead = if eclass != Some("moCompVertex_c") {
        None
    } else if reader.zeros(at, 4) && isclass(reader, at + 4, &["moContextChainComponent_c"])? {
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
        let tail = reader.p - name_tail::ZEROS;
        if context
            .value()
            .is_some_and(|value| value.get("form").as_str() == Some("B"))
            && is_handle_block_version(reader, tail)
            && reader.zeros(reader.p, name_tail::LEN - name_tail::ZEROS)
            && reader.eq(tail + name_tail::LEN, &[0xff, 0xfe, 0xff])
        {
            reader.p = tail + name_tail::LEN;
            let nm = V::Str(reader.cstring()?);
            return Ok(V::List(vec![V::from(entry), V::None, nm]));
        }
        if reader.zeros(reader.p, 14) && objat(reader, reader.p + 14) {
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
        let nm = if reader.eq(reader.p, &[0xff, 0xfe, 0xff]) {
            V::Str(reader.cstring()?)
        } else {
            V::None
        };
        return Ok(V::List(vec![V::from(entry), V::None, nm]));
    }
    // A vertex or face with a name writes its handle block without the trailing zero bytes, so that
    // the name follows it at once; before 10000 the block stands four bytes nearer.
    let block = at + NAMED_VERTEX_LEAD
        - if before_named_string(reader) {
            NAMED_VERTEX_NEAR
        } else {
            0
        };
    let name_at = block + named_block_len(reader);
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
        reader.eq(block + sentinels, pair)
            && reader
                .pu32(block + reserved)
                .is_ok_and(|word| word == reserved_word)
            && (reader.zeros(block + version, tail - version)
                || is_handle_block_version(reader, block + version))
            && reader.zeros(tail_at, zero_tail)
            && reader.eq(name_at, &[0xff, 0xfe, 0xff])
    };
    let named_len = if sentinels() {
        Some(name_at - block)
    } else {
        named_words_block(reader, block).then_some(named_block_len(reader))
    };
    if let Some(len) = named_len.filter(|_| {
        (eclass == Some("moCompVertex_c") || (in_extent && eclass == Some("moCompFace_c")))
            && reader.zeros(at, NAMED_VERTEX_LEAD)
    }) {
        reader.p = block + len;
        let nm = V::Str(reader.cstring()?);
        return Ok(V::List(vec![V::from(entry), V::None, nm]));
    }
    if eclass == Some("moCompVertex_c")
        && reader.zeros(at, 6)
        && (reader.eq(at + 6 + 20, &m3())
            || (reader.zeros(at + 6 + 32, 4) && isver(reader, at + 6 + 36)))
    {
        reader.skip(6);
        let at = reader.p + 40;
        let word = reader.pu16(at + 14)?;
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
        && isclass(reader, at + 4, &["moContextChainComponent_c"])?
    {
        reader.skip(4);
        let chain = reader.ptr(None)?;
        let mut tail = zeros12_then(&[0xff; 4]);
        tail.extend_from_slice(&[0, 0]);
        if !reader.eq(reader.p, &tail) || !objat(reader, reader.p + tail.len()) {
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
                && reader.zeros(box_at + 32, 4)
                && ((reader.zeros(box_at + 44, 2)
                    && (objat(reader, box_at + FACE_BOX_TAIL)
                        || matches!(
                            back_ref_class(reader, box_at + FACE_BOX_TAIL),
                            Some("moSolidRef_w" | "moConstSurfRef_w")
                        )))
                    || objat(reader, box_at + FACE_BOX_TAIL - 2)
                    || (reader.zeros(box_at + 44, 2) && objat(reader, box_at + FACE_BOX_TAIL + 4)))
        };
        let three = reader
            .find(&M12345, at, at + FACE_HANDLE_REACH)
            .filter(|&run| {
                reader.zeros(run + 12, 4)
                    && reader.zeros(run + 20, 12)
                    && boxed(run + FACE_BOX_LEAD)
            })
            .map(|run| run + FACE_BOX_LEAD);
        let two = || {
            reader
                .find(&M12345[..8], at, at + FACE_HANDLE_REACH)
                .filter(|&run| {
                    !reader.eq(run + 8, &M12345[..4])
                        && reader.zeros(run + 8, 4)
                        && reader.zeros(run + 16, FACE_TWO_RUN_ZEROS)
                        && boxed(run + FACE_TWO_RUN_BOX_LEAD)
                })
                .map(|run| run + FACE_TWO_RUN_BOX_LEAD)
        };
        let words = || {
            // Three u32 in place of the -12345 run.
            (at..at + FACE_HANDLE_REACH)
                .find(|&run| {
                    reader.zeros(run + 12, 4)
                        && isver(reader, run + 16)
                        && reader.zeros(run + 20, 12)
                        && boxed(run + FACE_BOX_LEAD)
                })
                .map(|run| run + FACE_BOX_LEAD)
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
                && !objat(reader, reader.p + 2)
                && objat(reader, reader.p + 6)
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
                back_ref_class(reader, reader.p),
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
        let bare = reader
            .find(&M12345, at, at + FACE_HANDLE_REACH)
            .filter(|&run| {
                reader.zeros(run + 12, 4)
                    && reader.zeros(run + 20, 12)
                    && !reader.zeros(run + FACE_BOX_LEAD, 4)
            })
            .and_then(|run| {
                let after = run + FACE_BOX_LEAD + 4;
                (0..=FACE_BARE_TAIL_ZEROS)
                    .find(|&t| reader.zeros(after, t) && objat(reader, after + t))
                    .map(|t| (run, after + t))
            });
        if let Some((run, next)) = bare {
            // The face's handle block (of a face or a surface body) with an identifier in place
            // of the box, then zero bytes up to the next object.
            let words = reader.slice(at, run - at).to_vec();
            reader.p = run + FACE_BOX_LEAD;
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
        && reader.eq(at + FACE_ENTITY_BLOCK - 6, &[0xff, 0xff, 0xff, 0xff, 0, 0])
        && objat(reader, at + FACE_ENTITY_BLOCK)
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
                && isver(reader, at + k)
                && reader.zeros(at + k + 4, z)
                && body_handle_block(reader, at + k + 4 + z).is_some()
        })
        .map_or(at, |(k, z)| at + k + 4 + z);
    let block = body_handle_block(reader, block_at).and_then(|second| {
        let word_end = second + BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD + 4;
        [BODY_HANDLE_TAIL_ZEROS, BODY_HANDLE_SHORT_TAIL_ZEROS]
            .into_iter()
            .find(|&z| {
                eclass == Some("moCompSurfaceBody_c")
                    && reader.zeros(word_end, z)
                    && (objat(reader, word_end + z) || reader.eq(word_end + z, &[0xff, 0xff]))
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
        reader.p = second + BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD;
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
        let reach = (reader.p..reader.p + GROUP_POINT_REACH)
            .find(|&q| objat(reader, q))
            .unwrap_or(reader.p + GROUP_POINT_REACH);
        if let Some(run) = reader.find(&M12345, reader.p, reach) {
            let start = reader.p;
            // The group's handle block (three i32 `-12345`, u32 `0` and the version), then its
            // point form.
            reader.p = run + GROUP_POINT_AFTER_RUN;
            if let Some(end) = [0, 4]
                .into_iter()
                .find_map(|lead| group_curve_end(reader, reader.p + lead))
            {
                // The curve's tail: zero bytes, f64 `1`, a flag byte, two i32 `-1` and zero bytes,
                // then i32 `-1`, u16 `0`, its parameter range and two f64 `-1`, and zero bytes up
                // to the next object.
                let words_before = reader.slice(start, run - start).to_vec();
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
                let words_before = reader.slice(start, run - start).to_vec();
                reader.p = point_at;
                let point = f64s(reader, (words - point_at) / 8)?;
                reader.p = words + 4;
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
        && reader.ffs(reader.p + 1, 8)
        && reader.zeros(reader.p + 9, CURVE_FLAG_TAIL_ZEROS)
        && objat(reader, reader.p + 9 + CURVE_FLAG_TAIL_ZEROS)
    {
        // The curve's flag byte, two i32 `-1` and six zero bytes.
        let flag = reader.u8()?;
        reader.skip(8 + CURVE_FLAG_TAIL_ZEROS);
        return Ok(V::map([("entry", V::from(entry)), ("flag", V::from(flag))]));
    }
    if me == "moPointRef_w"
        && eclass == Some("moCompSketchEntHandle_c")
        && !objat(reader, reader.p)
        && objat(reader, reader.p + 24)
        && (0..3).all(|i| reader.pf64(reader.p + 8 * i).is_ok_and(f64::is_finite))
    {
        // The point's coordinates in place of its backed-up point object.
        let point = f64s(reader, 3)?;
        return Ok(V::map([("entry", V::from(entry)), ("point", point)]));
    }
    if eclass == Some("moCompFace_c") && !reader.st.mate {
        if let Some((box_at, z)) = face_two_handle_box(reader, at) {
            // Words, i32 `-1`, u32 `0`, two i32 `-12345`, u32 `0`, a u32, eight zero bytes,
            // the face's box (four f64), u32 `0`, two u32, zero bytes and the name.
            let words = reader.slice(at, box_at - at).to_vec();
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

/// The zero bytes between a face reference's handle version and its box.
const FACE_TWO_HANDLE_BOX_LEAD: usize = 8;

/// The box of a face reference's two-handle form at `at` and the zero bytes from its two u32 to
/// the face's name (none when the next object or a counted name list follows them): words without `ff` bytes, i32 `-1`, u32 `0`, two i32 `-12345`, u32 `0`, a
/// u32 (the version or another word) and eight zero bytes before the box.
fn face_two_handle_box(reader: &Reader<'_>, at: usize) -> Option<(usize, Option<usize>)> {
    let run = reader.find(&M12345[..8], at, at + EDGE_TWO_HANDLE_REACH)?;
    let lead = run.checked_sub(8)?;
    if lead < at
        || reader.slice(at, lead - at).contains(&0xff)
        || !reader.ffs(lead, 4)
        || !reader.zeros(lead + 4, 4)
        || !reader.zeros(run + 8, 4)
        || !reader.zeros(run + TWO_HANDLE_RUN + 4, FACE_TWO_HANDLE_BOX_LEAD)
    {
        return None;
    }
    let box_at = run + TWO_HANDLE_RUN + 4 + FACE_TWO_HANDLE_BOX_LEAD;
    let words_end = box_at + 32 + 12;
    if !reader.zeros(box_at + 32, 4) {
        return None;
    }
    if objat(reader, words_end)
        || (reader.pu16(words_end).is_ok_and(|n| n != 0)
            && reader.eq(words_end + 2, &[0xff, 0xfe, 0xff]))
    {
        return Some((box_at, None));
    }
    (0..=EDGE_TWO_HANDLE_NAME_LEAD)
        .take_while(|&z| reader.zeros(words_end, z))
        .find(|&z| reader.eq(words_end + z, &[0xff, 0xfe, 0xff]))
        .map(|z| (box_at, Some(z)))
}

/// How far a point reference's words run to its handle block.
const POINT_HANDLE_REACH: usize = 200;
/// The most zero bytes between that block and the point.
const POINT_HANDLE_ZEROS: usize = 16;

/// Where a point reference's point starts after words without `ff` bytes and its handle block
/// (three i32 `-12345`, u32 `0` and the version), when the next object follows the point.
pub(crate) fn point_after_handle(r: &Reader<'_>) -> Option<usize> {
    let run = r.find(&M12345, r.p, r.p + POINT_HANDLE_REACH)?;
    if r.slice(r.p, run - r.p).contains(&0xff) || !r.zeros(run + M12345.len(), 4) {
        return None;
    }
    let after = run + GROUP_POINT_AFTER_RUN;
    (0..=POINT_HANDLE_ZEROS)
        .take_while(|&z| r.zeros(after, z))
        .map(|z| after + z)
        .find(|&q| (0..3).all(|i| r.pf64(q + 8 * i).is_ok_and(f64::is_finite)) && objat(r, q + 24))
}

/// Where an entity group curve's parameter range starts and where its tail ends.
struct GroupCurveEnd {
    range: usize,
    next: usize,
}

/// The most zero bytes between an entity group curve's values and the next object.
const GROUP_CURVE_ZEROS: usize = 96;
/// The bytes before that curve's parameter range: i32 `-1` and u16 `0`.
const GROUP_CURVE_RANGE_LEAD: usize = 6;

/// The tail of an entity group curve after its handle block's version, at `at`.
fn group_curve_end(r: &Reader<'_>, at: usize) -> Option<GroupCurveEnd> {
    let mut tail = ref_curve_tail_end(r, at)?;
    if r.eq(tail, &[1, 0, 0, 0]) && r.ffs(tail + 4, 4) {
        // u32 `1` before the i32 `-1`.
        tail += 4;
    }
    if !r.ffs(tail, 4) || !r.zeros(tail + 4, 2) {
        return None;
    }
    let range = tail + GROUP_CURVE_RANGE_LEAD;
    let values = (0..4).all(|i| r.pf64(range + 8 * i).is_ok_and(f64::is_finite));
    let after = range + 32;
    let zeros = (0..=GROUP_CURVE_ZEROS)
        .take_while(|&z| r.zeros(after, z))
        .last()?;
    let next = if objat(r, after + zeros) {
        after + zeros
    } else {
        // Two end points and a small u32 count after the zero bytes.
        let points = after + zeros;
        let ok = (0..6).all(|i| {
            r.pf64(points + 8 * i)
                .is_ok_and(|v| v.is_finite() && v.abs() < GROUP_CURVE_POINT_LIMIT)
        }) && r
            .pu32(points + 48)
            .is_ok_and(|n| (1..=GROUP_CURVE_POINT_COUNT_MAX).contains(&n));
        if !ok {
            return None;
        }
        points + 52
    };
    values.then_some(GroupCurveEnd { range, next })
}

/// The largest coordinate, in metres, of an entity group curve's end points.
const GROUP_CURVE_POINT_LIMIT: f64 = 1.0e3;
/// The largest u32 count after those points.
const GROUP_CURVE_POINT_COUNT_MAX: u32 = 16;

/// How far an entity group reference's words run to its handle block.
const GROUP_POINT_REACH: usize = 400;
/// The bytes from that block's first i32 `-12345` to the zero bytes before its point: three
/// i32 `-12345`, u32 `0` and the version.
const GROUP_POINT_AFTER_RUN: usize = 20;

/// The zero bytes after a curve reference's two i32 `-1`.
const CURVE_FLAG_TAIL_ZEROS: usize = 6;

/// How far a reference's words run to its two-handle block.
const EDGE_TWO_HANDLE_REACH: usize = 160;
/// The most zero bytes between that block and the entity's name.
const EDGE_TWO_HANDLE_NAME_LEAD: usize = 48;

/// The zero bytes before the i32 `-1` that can stand in an in-context body's lead.
const IN_CONTEXT_BODY_FFS_AT: usize = 12;
/// The zero bytes after that `-1`, before the body's u32 `1`.
const IN_CONTEXT_BODY_FFS_TAIL: usize = 4;

/// Whether the `z` bytes at the reader are twelve zero bytes, i32 `-1` and four zero bytes.
fn in_context_body_ffs_lead(r: &Reader<'_>, z: usize) -> bool {
    z == IN_CONTEXT_BODY_FFS_AT + 4 + IN_CONTEXT_BODY_FFS_TAIL
        && r.zeros(r.p, IN_CONTEXT_BODY_FFS_AT)
        && r.ffs(r.p + IN_CONTEXT_BODY_FFS_AT, 4)
        && r.zeros(r.p + IN_CONTEXT_BODY_FFS_AT + 4, IN_CONTEXT_BODY_FFS_TAIL)
}

/// How far the box of an in-context face can stand after its context component.
const IN_CONTEXT_FACE_VALUES_REACH: usize = 256;

/// Whether an in-context face's box stands at `at`: four f64 (the first `ones` of magnitude 1),
/// u32 `1` and a compressed body, then u16 `0`, two u32, u16 `0` and the next object.
fn in_context_face_body_at(r: &Reader<'_>, at: usize, ones: usize) -> bool {
    let body_at = at + 32;
    // The body's end: its header (a zero byte, u32, zero byte), its length and the bytes.
    let body_end = r
        .pu32(body_at + 10)
        .ok()
        .and_then(|b| usize::try_from(b).ok())
        .map(|b| body_at + 14 + b);
    (0..ones).all(|k| r.pf64(at + 8 * k).is_ok_and(|v| v.abs() == 1.0))
        && r.eq(body_at, &[1, 0, 0, 0])
        && super::feature::isblob(r, body_at + 4).unwrap_or(false)
        && body_end.is_some_and(|end| r.zeros(end, 2) && r.zeros(end + 10, 2) && objat(r, end + 12))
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
    let values_at = at + IN_CONTEXT_CYLINDER_LEAD + 4;
    let tail = values_at + 8 * IN_CONTEXT_CYLINDER_VALUES;
    (r.zeros(at, IN_CONTEXT_CYLINDER_LEAD)
        && r.ffs(at + IN_CONTEXT_CYLINDER_LEAD, 4)
        && r.zeros(tail, IN_CONTEXT_CYLINDER_TAIL)
        && r.eq(tail + IN_CONTEXT_CYLINDER_TAIL, &IN_CONTEXT_CYLINDER_END))
    .then_some((
        values_at,
        tail + IN_CONTEXT_CYLINDER_TAIL + IN_CONTEXT_CYLINDER_END.len(),
    ))
}

/// The most zero bytes between an in-context body's context component and its u32 `1`.
const IN_CONTEXT_BODY_LEAD: usize = 32;
/// How far the next object can stand after an in-context body's compressed body.
const IN_CONTEXT_TAIL_REACH: usize = 64;

/// `entname`: an entity's optional name after its backed-up geometry.
/// The zero bytes before an entity's name.
const ENTITY_NAME_LEAD: usize = 6;

/// Whether six zero bytes and the next object, with no name, stand where an entity's name can.
fn zeros_before_object_at(r: &Reader<'_>) -> bool {
    r.zeros(r.p, ENTITY_NAME_LEAD) && objat(r, r.p + ENTITY_NAME_LEAD) && !objat(r, r.p + 2)
}

fn entname(r: &mut Reader<'_>) -> Res<V> {
    if let Some(z) = [ENTITY_NAME_LEAD, ENTITY_NAME_LONG_LEAD]
        .into_iter()
        .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
    {
        r.skip(z);
        return Ok(V::Str(r.cstring()?));
    }
    if r.eq(r.p, &[0, 0]) && r.eq(r.p + 2, &[0xff, 0xfe, 0xff]) {
        r.skip(2);
        return Ok(V::Str(r.cstring()?));
    }
    if zeros_before_object_at(r) {
        // Six zero bytes and no name before the next object.
        r.skip(ENTITY_NAME_LEAD);
        return Ok(V::None);
    }
    if r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, &["moSkIntersectInfo_c"])? {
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

/// `moSkIntersectInfo_c` (`skintersect`).
pub(crate) fn skintersect(r: &mut Reader<'_>) -> Res<V> {
    let b = r.slice(r.p, 20).to_vec();
    r.skip(20);
    let name = if r.eq(r.p, &[0xff, 0xfe, 0xff]) {
        V::Str(r.cstring()?)
    } else {
        V::None
    };
    Ok(V::map([("record", V::Bytes(b)), ("name", name)]))
}

/// The most bytes between a mate reference's entity and its -12345 words.
const MATE_REFERENCE_REACH: usize = 128;

/// The oldest version number a sketch-entity handle block can hold.
const HANDLE_VERSION_MIN: u32 = 3000;

/// The zero bytes of a handle block's zero version and the twelve zero bytes after it.
const HANDLE_ZERO_VERSION_TAIL: usize = 16;

/// Whether a sketch-entity handle block's version slot at `at` holds a
/// version number: a `SolidWorks` version, or a number from
/// `HANDLE_VERSION_MIN` up to 9000.
fn handle_version(r: &Reader<'_>, at: usize) -> bool {
    isver(r, at)
        || is_handle_block_version(r, at)
        || r.pu32(at)
            .is_ok_and(|v| (HANDLE_VERSION_MIN..9000).contains(&v))
}

/// Whether a curve's parameter range stands at `at`: two finite increasing
/// f64, then byte `0` and two i32 `-1`, or byte `1` and a compressed body.
fn curve_range_at(r: &Reader<'_>, at: usize) -> bool {
    let (Ok(start), Ok(end)) = (r.pf64(at), r.pf64(at + 8)) else {
        return false;
    };
    start.is_finite()
        && end.is_finite()
        && start < end
        && ((r.eq(at + 16, &[0]) && r.ffs(at + 17, 8))
            || (r.eq(at + 16, &[1]) && super::feature::isblob(r, at + 17).unwrap_or(false)))
}

/// `cseh_tail`: a `moCompSketchEntHandle_c`'s tail; `nok`: no
/// leading u32.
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
        if r.zeros(r.p, 14) && tagword(r.pu16(r.p + 14)?) {
            r.skip(14);
        } else if r.eq(r.p, &[0, 0]) && objat(r, r.p + 2) {
            // A context component of form C ends with the zero bytes and i32
            // -1 itself: u16 0 follows it.
            r.skip(2);
        } else if let Some(z) =
            (1..CSEH_NAME_REACH).find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
        {
            r.skip(z);
            return Ok(V::List(vec![V::from(c2), V::Str(r.cstring()?)]));
        } else if let Some(at) = versioned_name_at(r, r.p) {
            r.p = at;
            return Ok(V::List(vec![V::from(c2), V::Str(r.cstring()?)]));
        } else if r.zeros(r.p, 12) && r.eq(r.p + 12, &[1, 0, 0, 0, 0, 0]) {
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
                r.pf64(r.p + CSEH_POINT_LEAD + 8 * i).is_ok_and(|v| {
                    v == 0.0 || (CSEH_POINT_MIN..FACE_FORM_BOX_LIMIT).contains(&v.abs())
                })
            })
            && objat(r, r.p + CSEH_POINT_LEAD + 24)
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
        let two = r.eq(p + 20, &M12345[..8]) && r.zeros(p + 28, 4);
        // The version u32 of the block: zero, or a handle block version.
        let version_word = r.zeros(p + 32, 4) || handle_version(r, p + 32);
        let named =
            if two && version_word && r.zeros(p + 36, 18) && r.eq(p + 54, &[0xff, 0xfe, 0xff]) {
                Some(54)
            } else {
                named_words_block(r, p).then(|| named_block_len(r))
            };
        if let Some(len) = named {
            r.skip(len);
            return Ok(V::List(vec![V::None, V::Str(r.cstring()?)]));
        }
        if two && handle_version(r, p + 32) && r.zeros(p + 36, 8) && curve_range_at(r, p + 44) {
            // Eight zero bytes and the curve's parameter range after the
            // version.
            r.skip(44);
            let range = f64s(r, 2)?;
            return Ok(V::List(vec![V::None, range]));
        }
        if two
            && handle_version(r, p + 32)
            && r.zeros(p + 36, 8)
            && r.st.sk.mirror()
            && super::feature::ref_plane::plane_geom_point_at(r, p + 44)
        {
            // Eight zero bytes after the version, then a plane geometry's point form.
            r.skip(44);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if two && (handle_version(r, p + 32) || r.zeros(p + 32, 4)) && r.zeros(p + 36, 20) {
            r.skip(56);
            if r.eq(r.p, &[0, 0, 0xff, 0xfe, 0xff]) {
                r.skip(2);
                return Ok(V::List(vec![V::None, V::Str(r.cstring()?)]));
            }
            return Ok(V::List(vec![V::None, V::None]));
        } else if two && version_word && r.zeros(p + 36, 16) && !r.zeros(p + 52, 4) {
            r.skip(52);
            return Ok(V::List(vec![V::None, entname(r)?]));
        } else if two && handle_version(r, p + 32) && r.zeros(p + 36, 12) && !r.zeros(p + 48, 4) {
            r.skip(48);
            return Ok(V::List(vec![V::None, entname(r)?]));
        }
        if two
            && r.zeros(p + 32, HANDLE_ZERO_VERSION_TAIL)
            && !r.zeros(p + 32 + HANDLE_ZERO_VERSION_TAIL, 4)
        {
            // A version of `0` and twelve zero bytes.
            r.skip(32 + HANDLE_ZERO_VERSION_TAIL);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if two && handle_version(r, p + 32) && r.zeros(p + 36, 8) && !r.zeros(p + 44, 4) {
            // Eight zero bytes after the version.
            r.skip(44);
            return Ok(V::List(vec![V::None, entname(r)?]));
        }
        let long_lead = isver(r, p)
            .then(|| {
                let lead = (0..EXT_TRANSFORMS_LEAD)
                    .take_while(|&z| r.zeros(p + 4 + z, 1))
                    .count();
                p + 4 + lead
            })
            .filter(|&start| {
                super::feature::component_transform::component_transforms_at(r, start)
                    && super::feature::component_transform::component_transform_pair_end(r, start)
                        .is_some_and(|end| handle_tail_at(r, end))
            });
        if let Some(start) = long_lead {
            // The version and a long zero run before the component transforms.
            r.p = start;
            return cseh_transforms(r);
        }
        if !r.eq(p + 20, &m3())
            && (!r.zeros(p + 32, 4) || !isver(r, p + 36))
            && super::feature::component_transform::component_transforms_at(r, p)
        {
            return cseh_transforms(r);
        }
        if !r.eq(p + 20, &m3()) && (!r.zeros(p + 32, 4) || !isver(r, p + 36)) {
            return Err(bad(format!("cseh -12345 run at {p}")));
        }
        let q = r.p + 40;
        if let Some(at) = [q + 16, q + 12].into_iter().find(|&at| {
            r.zeros(q, 12)
                && (at == q + 12 || r.ffs(q + 12, 4))
                && (curve_range_at(r, at) || arc_range_before_circle_at(r, at))
        }) {
            // Twelve zero bytes, an optional i32 `-1` and the curve's parameter range after the
            // version.
            r.p = at;
            let range = f64s(r, 2)?;
            return Ok(V::List(vec![V::None, range]));
        }
        let w = r.pu16(q + 14)?;
        let point_end = q + 16 + POINT_BYTES;
        let backed = r.zeros(q + 16, 2) && backed_geometry_at(r, q + 18);
        let point_tail = if !r.zeros(q, 12) || !r.ffs(q + 12, 4) || backed {
            None
        } else if r.eq(point_end, &[1, 0, 0])
            && (objat(r, point_end + 3)
                || r.zeros(point_end + 3, 8)
                || super::feature::flag_run_end(r, point_end + 3).is_some())
        {
            Some(3)
        } else if (objat(r, point_end) && !r.eq(point_end, &[0, 0]) && !r.st.sk.pattern_direction())
            || (r.st.sk.mirror()
                && r.pf64(point_end)
                    .is_ok_and(|v| v.is_finite() && v.abs() < FACE_FORM_BOX_LIMIT)
                && r.zeros(point_end + 16, 24))
        {
            Some(0)
        } else if r.pf64(point_end).is_ok_and(|v| v == 1.0)
            && r.zeros(point_end + 8, 4)
            && objat(r, point_end + 12)
        {
            Some(12)
        } else if r.zeros(point_end, 4) && objat(r, point_end + 4) {
            Some(4)
        } else if !(r.st.end_target && r.zeros(q + 16, 8)) && framed_values_after_point(r, q + 16) {
            // In a framed feature's block, the feature's own values up to its next object.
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
            r.p = q + 16;
            let point = f64s(r, 3)?;
            r.skip(tail);
            return Ok(V::List(vec![V::None, point]));
        }
        if r.zeros(q, 12)
            && !r.ffs(q + 12, 4)
            && objat(r, q + 12 + POINT_BYTES)
            && r.pf64(q + 12).is_ok_and(f64::is_finite)
        {
            // A point handle with no i32 `-1`: twelve zero bytes after the
            // version, then the point before the next object.
            r.p = q + 12;
            let point = f64s(r, 3)?;
            return Ok(V::List(vec![V::None, point]));
        }
        if r.st.sk.mirror()
            && r.zeros(q, 12)
            && super::feature::ref_plane::plane_geom_point_at(r, q + 12)
        {
            // Twelve zero bytes after the version, then a plane geometry's point form.
            r.p = q + 12;
            return Ok(V::List(vec![V::None, V::None]));
        }
        if r.st.reference.plane_tail
            && r.zeros(q, 12)
            && !r.ffs(q + 12, 4)
            && !tagword(w)
            && r.pf64(q + 12)
                .is_ok_and(|v| v.is_finite() && v != 0.0 && v.abs() < FACE_FORM_BOX_LIMIT)
        {
            // The face form: twelve zero bytes after the version, then the box.
            r.skip(52);
            return Ok(V::List(vec![V::None, V::None]));
        } else if two && isver(r, p + 32) && r.zeros(p + 36, 12) && !r.zeros(p + 48, 4) {
            r.skip(48);
            return Ok(V::List(vec![V::None, V::None]));
        }
        if r.zeros(q, 14) && (tagword(w) || (w == 0 && !r.zeros(q + 16, 2))) {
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

/// The most u32 pairs a sketch's settings words count before its last object.
const SETTINGS_WORD_PAIRS: usize = 16;
/// The zero bytes before that count.
const SETTINGS_WORD_LEADS: [usize; 2] = [8, 16];
/// The zero bytes after those pairs.
const SETTINGS_WORD_TRAILS: [usize; 2] = [12, 4];

/// The zero bytes before an entity's name after backed-up geometry that ends with a point.
const ENTITY_NAME_LONG_LEAD: usize = 12;

/// The zero bytes between the i32 `-1` and the name of a handle whose context component a version
/// follows.
const VERSIONED_NAME_ZEROS: usize = 10;

/// Where the name `CString` of a handle stands whose context component ends at `at`: after a handle
/// block version, twelve zero bytes, i32 `-1` and ten zero bytes.
fn versioned_name_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    let zeros = at + 4 + zeros12_then(&[0xff; 4]).len();
    let name = zeros + VERSIONED_NAME_ZEROS;
    (handle_version(r, at)
        && r.eq(at + 4, &zeros12_then(&[0xff; 4]))
        && r.zeros(zeros, VERSIONED_NAME_ZEROS)
        && r.eq(name, &[0xff, 0xfe, 0xff]))
    .then_some(name)
}

/// The most zero bytes between a handle tail's context component and the
/// entity name.
const CSEH_NAME_REACH: usize = 32;
/// The twelve zero bytes and i32 `-1` before the point of a context component's tail.
const CSEH_POINT_LEAD: usize = 16;
/// The smallest non-zero magnitude of a coordinate of that point; the
/// standard tail's pointer and name read as smaller values.
const CSEH_POINT_MIN: f64 = 1.0e-30;

/// The most items a sheet-metal sketch's bend block writes.
const BEND_ITEMS_MAX: usize = 256;
/// The second word of a bend block's head.
const BEND_HEAD_WORD: u32 = 16;

/// The zero bytes after a bend block's closing flag, before the sketch's settings.
const BEND_TAIL_ZEROS: usize = 23;
/// The largest reference type in a bend item.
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
        && (objat(r, q + 4)
            || bend_ref_words(r, q + 4).is_some_and(|len| objat(r, q + 4 + len))
            || r.eq(q + 2, &BEND_NULL_REF))
}

/// The bytes between a bend item reference's u16 and its object: [`BEND_REF_WORDS`], or u16 `0`, a
/// small u32 and u32 `0` or `1`.
fn bend_ref_words(r: &Reader<'_>, at: usize) -> Option<usize> {
    (r.eq(at, &BEND_REF_WORDS)
        || (r.zeros(at, 2)
            && r.pu32(at + 2)
                .is_ok_and(|w| w <= u32::from(BEND_REF_TYPE_MAX))
            && r.pu32(at + 6).is_ok_and(|w| w <= 1)))
    .then_some(BEND_REF_WORDS.len())
}

/// The reference classes of a bend item.
const BEND_REF_CLASSES: [&str; 3] = ["moLoopRef_c", "moEdgeRef_c", "moFaceRef_c"];

/// The largest third u32 of a bend item's head.
const BEND_ITEM_WORD_MAX: u32 = 64;

/// Whether a bend item starts at `q`: u32 `0`, u32 `1`, a small u32 and i32 `-2`.
fn bend_item_at(r: &Reader<'_>, q: usize) -> bool {
    r.eq(q, &[0, 0, 0, 0, 1, 0, 0, 0])
        && r.pu32(q + 8).is_ok_and(|w| w <= BEND_ITEM_WORD_MAX)
        && r.eq(q + 12, &[0xfe, 0xff, 0xff, 0xff])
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
        && r.pu32(r.p + 6).is_ok_and(|w| w == BEND_HEAD_WORD)
        && r.pu32(r.p + 10).is_ok_and(|w| w == 1)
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
            if r.zeros(r.p, 2) && bend_ref_at(r, r.p + 2) {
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
        if r.zeros(r.p, 8) && isver(r, r.p + 8) && r.zeros(r.p + 12, 4) {
            // The last reference's version after two u32 `0`, and u32 `0`.
            r.skip(8);
            version = V::from(r.u32()?);
            r.skip(4);
        }
        if r.zeros(r.p, 2) && r.eq(r.p + 2, &bend_item_block()) {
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
    let full = r.u8()?;
    if full > 1 {
        return Err(bad("bend frame flag"));
    }
    let frame = f64s(r, if full != 0 { 12 } else { 3 })?;
    if r.f64()? != 1.0 {
        return Err(bad("bend frame scale"));
    }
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

/// The class of the earlier object that a back-reference at `at` names (a u16 index, or `ff 7f`
/// and a u32 index).
pub(crate) fn back_ref_class<'a>(r: &'a Reader<'_>, at: usize) -> Option<&'a str> {
    let word = r.pu16(at).ok()?;
    let index = if word == 0x7fff {
        r.pu32(at + 2).ok().filter(|v| v & 0x8000_0000 == 0)?
    } else if word != 0 && word & 0x8000 == 0 {
        u32::from(word)
    } else {
        return None;
    };
    r.objs.get(&index).map(|class| &**class)
}

/// The most u32 a counted face-word block before a sketch's face reference holds.
const SKETCH_FACE_WORD_COUNT_MAX: usize = 8;
/// The largest first u32 before a face reference after a sketch's chains.
const SKETCH_FACE_WORD_MAX: u32 = 16;
/// The bytes before a sketch's face words after bend lines when two u16 flags stand there: four
/// zero bytes and the flags.
const FLAGGED_FACE_LEAD: usize = 8;

/// Whether a sketch's face words after bend lines start at `at` with four zero bytes and two u16
/// flags, not both `0`: the flags, four small u32 and the face reference.
fn flagged_face_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 4)
        && !r.zeros(at + 4, 4)
        && r.pu16(at + 4).is_ok_and(|w| w <= 1)
        && r.pu16(at + 6).is_ok_and(|w| w <= 1)
        && (0..4).all(|i| {
            r.pu32(at + FLAGGED_FACE_LEAD + 4 * i)
                .is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX)
        })
        && objat(r, at + FLAGGED_FACE_LEAD + 16)
}
/// The most bytes between a sketch's settings and its profile data.
const PROFILE_DATA_REACH: usize = 48;
/// The most non-zero bytes (one u32 or f64) before a sketch's profile data.
const PROFILE_DATA_VALUE_BYTES: usize = 8;

/// The bytes from a component profile's version to the point of its
/// handle form: twelve zero bytes, i32 `-1`, a u32 and u16 `0`.
const COMP_PROFILE_HANDLE_POINT: usize = 22;
/// The zero bytes between a component profile's version and its point.
const COMP_PROFILE_POINT_LEAD: usize = 8;
/// The zero bytes between that point and its two u32.
const COMP_PROFILE_POINT_GAP: usize = 8;

/// The most bytes from a mesh facet vertex's component to its handle run.
const MESH_VERTEX_HANDLE_REACH: usize = 160;
/// The most zero bytes after a mesh facet vertex's version.
const MESH_VERTEX_ZEROS: usize = 32;
/// The most zero bytes between a mesh facet vertex's point and its name.
const MESH_VERTEX_NAME_REACH: usize = 32;

/// `moCompMeshFeatureFacetVertex_c`: a `moUnitComponent_c`, words up to a
/// handle run of three i32 `-12345`, u32 `0`, the version, zero bytes, the
/// backed-up point (`moPointBackedUpData_c`), zero bytes and the entity's
/// name.
pub(crate) fn meshvertex(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let Some(run) = r.find(&m3(), r.p, r.p + MESH_VERTEX_HANDLE_REACH) else {
        return Err(bad(format!("mesh vertex handle at +{}", r.p)));
    };
    let words = r.slice(r.p, run - r.p).to_vec();
    r.p = run + 12;
    r.expect_zeros(4, "mesh vertex u32 0")?;
    let version = r.u32()?;
    let z = (0..MESH_VERTEX_ZEROS)
        .take_while(|&k| r.zeros(r.p + k, 1))
        .count();
    r.skip(z);
    let point = r.ptr(Some(&["moPointBackedUpData_c"]))?;
    let Some(z) = (0..MESH_VERTEX_NAME_REACH)
        .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
    else {
        return Err(bad(format!("mesh vertex name at +{}", r.p)));
    };
    r.skip(z);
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

/// The largest box coordinate, in metres, that the face form of a handle tail
/// is read with.
const FACE_FORM_BOX_LIMIT: f64 = 1.0e3;

/// `moCompSketchEntHandle_c` (`compskent`).
pub(crate) fn compskent(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let id = r.u32()?;
    let stamp = r.u32()?;
    let handle = r.ptr(None)?;
    match (handle.class(), handle.value()) {
        (Some("sgPointHandle"), _) => r.note_sketch_point(id),
        (Some("sgLineHandle"), Some(slot)) => {
            if let Some(slot) = slot.as_int().and_then(|slot| u16::try_from(slot).ok()) {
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

/// The bytes of a silhouette tail before its backed-up geometry object: twelve zero bytes, i32
/// `-1` and two zero bytes.
const SILHOUETTE_OBJECT_TAIL: usize = 18;
/// The most zero bytes between a silhouette's backed-up geometry and its name.
const SILHOUETTE_NAME_LEAD: usize = 16;
/// The zero bytes a silhouette edge's handle block writes before its name
/// when it has no i32 `-1`.
const SILHOUETTE_BARE_ZEROS: usize = 22;

/// `moSplineControlPolygonControl_c`: the spline point it controls (a reference and a u16),
/// i32 `-1` and u32 `0`.
pub(crate) fn splinepolygon(r: &mut Reader<'_>) -> Res<V> {
    let point = super::feature::short_or_long_ref(r)?;
    let slot = r.u16()?;
    r.expect_bytes(&[0xff; 4], "spline polygon -1")?;
    r.expect_zeros(4, "spline polygon u32 0")?;
    Ok(V::map([("point", V::from(point)), ("slot", V::from(slot))]))
}

/// A spline control: its point, its slot, its index and `values` values.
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

/// The f64 values of a spline curvature control.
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

/// `moPointBackedUpData_c` (`pointbackup`).
pub(crate) fn pointbackup(r: &mut Reader<'_>) -> Res<V> {
    f64s(r, 3)
}

/// `sgEntHandle` (`enthandle`).
pub(crate) fn enthandle(r: &mut Reader<'_>) -> Res<V> {
    let slot = r.u16()?;
    r.u32()?;
    r.u32()?;
    if handle_word(r) {
        r.expect_bytes(&[0, 0], "ent handle u16 0")?;
    }
    Ok(V::from(slot))
}

/// A known class's tag (`w & 0x8000 and w != 0xffff and index in known`).
fn known_tag(r: &Reader<'_>, w: u16) -> bool {
    w & 0x8000 != 0 && w != 0xffff && r.known.contains_key(&u32::from(w & 0x7fff))
}

/// The bytes of a dimension parameter's post-value block before its
/// operands.
const DIM_PARAMETER_BLOCK: usize = 32;

/// The length of a group's last arc length dimension's tail before the relation groups.
const DIM_LAST_SHORT_TAIL: usize = 16;
/// The bytes of a dimension's tail handle and its u16 before the next count.
const DIM_HANDLE_TAIL: usize = 14;

/// The zero bytes before a spline's compressed body.
const SPLINE_BODY_LEAD: usize = 6;

/// The lengths of a dimension's tail before the next dimension; the shortest is an arc length
/// dimension's third handle and u16 `1`.
const DIM_TAIL_LENGTHS: [usize; 5] = [30, 32, 34, 36, 14];

/// The zero bytes before a relation group count that ends a dimension's tail.
const DIM_COUNT_LEAD_ZEROS: usize = 10;

/// The bytes of a handle object after its class.
const HANDLE_BODY: usize = 10;
/// The bytes of a handle object after its class below [`HANDLE_WORD_VERSION`].
const HANDLE_BODY_BEFORE_7000: usize = 6;
/// The bytes of a placeholder handle object after its class.
const PLACEHOLDER_HANDLE_BODY: usize = 14;
/// The bytes of an `sgEntHandle` object after its class.
const ENT_HANDLE_BODY: usize = 12;
/// The bytes of an `sgEntHandle` object after its class below [`HANDLE_WORD_VERSION`], which writes no u16 `0` after
/// its u32 values.
const ENT_HANDLE_BODY_BEFORE_7000: usize = crate::layout::ent_handle_body_before_7000::LEN;
/// The bytes of an `sgSlotHandle` cell after its handle's body and selector: a u16 point index,
/// i32 `-1` and u32 `0`.
const SLOT_HANDLE_CELL: usize = 10;

/// The bytes of the body of a handle object of `class` at `at`, and whether its body opens a
/// further object in place. `None` where `class` is no handle class.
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
        let first = r.pu32(at + 2).ok()?;
        let placeholder = slot == HANDLE_PLACEHOLDER
            && first != 0xffff_ffff
            && first != 0xffff_fffe
            && r.pu32(at + 6).ok()? == 0xffff_ffff
            && r.zeros(at + HANDLE_BODY, 4);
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
    let selector = r.pu16(at + body).ok()?;
    let (head, index) = if selector == 0x7fff {
        let long = r.pu32(at + body + 2).ok()?;
        (6, (long & 0x8000_0000 != 0).then_some(long & 0x7fff_ffff))
    } else {
        (
            2,
            (selector & 0x8000 != 0 && selector != 0xffff).then_some(u32::from(selector & 0x7fff)),
        )
    };
    let nested = index
        .and_then(|index| {
            classes
                .iter()
                .find(|(declared, _)| *declared == index)
                .map(|(_, class)| class.as_str())
                .or_else(|| r.known.get(&index).map(|class| &**class))
        })
        .is_some_and(|class| class == "sgSlotHandle");
    Some((body + head + SLOT_HANDLE_CELL, nested))
}

/// The values of each u16 that opens the tail of a dimension before swVersion 8000.
const SHORT_TAIL_WORDS: std::ops::RangeInclusive<u16> = 1..=3;

/// Whether the tail of a dimension before swVersion 8000 stands at `at`.
fn short_tail_at(r: &Reader<'_>, at: usize) -> bool {
    (0..3).all(|i| {
        r.pu16(at + dim_tail_8000::WORDS + 2 * i)
            .is_ok_and(|word| SHORT_TAIL_WORDS.contains(&word))
    }) && r
        .pu32(at + dim_tail_8000::ZERO)
        .is_ok_and(|word| word == dim_tail_8000::ZERO_VALUE)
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
    let mut handles = 0;
    while !short_tail_at(r, at) {
        let word = r.pu16(at).ok()?;
        let (head, class, opens) = if word == 0xffff {
            let len = usize::from(r.pu16(at + 4).ok()?);
            let class: String = r
                .slice(at + 6, len)
                .iter()
                .map(|&b| char::from(b))
                .collect();
            classes.push((counter, class.clone()));
            counter = counter.checked_add(1)?;
            (6 + len, class, true)
        } else if word == 0x7fff {
            let long = r.pu32(at + 2).ok()?;
            let index = long & 0x7fff_ffff;
            if long & 0x8000_0000 == 0 {
                (6, named(&objects, &r.objs, index)?, false)
            } else {
                (6, named(&classes, &r.known, index)?, true)
            }
        } else if word & 0x8000 != 0 {
            (
                2,
                named(&classes, &r.known, u32::from(word & 0x7fff))?,
                true,
            )
        } else if word != 0 {
            (2, named(&objects, &r.objs, u32::from(word))?, false)
        } else {
            return None;
        };
        let mut body = 0;
        if opens {
            objects.push((counter, class.clone()));
            counter = counter.checked_add(1)?;
            let (length, nested) = handle_body_length(r, at + head, &class, &classes)?;
            body = length;
            if nested {
                // A further slot handle written in place takes the next index.
                objects.push((counter, "sgSlotHandle".to_owned()));
                counter = counter.checked_add(1)?;
            }
        } else if !class.ends_with("Handle") {
            return None;
        }
        at += head + body;
        handles += 1;
    }
    Some((handles, at))
}

/// `sgPntPntDist`, `sgCircleDim`, ... (`pntpntdist`).
pub(crate) fn pntpntdist(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class();
    r.expect_zeros(4, "dim u32 0")?;
    let word = r.pu16(r.p)?;
    let p = if word != 0 && word & 0x8000 == 0 && word != 0x7fff {
        let parameter = r.ptr(None)?;
        r.expect_zeros(2, "dim parameter reference u16 0")?;
        let shift = usize::from(ver_or(r, 0) >= 18000);
        let block = r.p;
        r.skip(DIM_PARAMETER_BLOCK + shift);
        let count = r.pu16(block + 24 + shift)?;
        for _ in 0..count {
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
        // The next dimension, or after a group's last dimension the next group's count, follows
        // the parameter.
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
    if r.st.sk.dimlast()
        && r.pu16(r.p + DIM_LAST_SHORT_TAIL)
            .is_ok_and(|n| (1..4096).contains(&n))
        && r.zeros(r.p + DIM_LAST_SHORT_TAIL + 2, 8)
        && r.ffs(r.p + DIM_LAST_SHORT_TAIL + 10, 4)
    {
        // An arc length dimension's third handle, u16 `1` and u16 `0`, then the first relation
        // group's count and its first relation.
        skip_tail_handle(r, DIM_LAST_SHORT_TAIL)?;
        return Ok(V::from(p));
    }
    if r.st.sk.dimlast()
        && r.pu16(r.p + DIM_HANDLE_TAIL)
            .is_ok_and(|n| (1..4096).contains(&n))
        && isdim(r, r.p + DIM_HANDLE_TAIL + 2)?
    {
        // The last dimension's handle and u16, then the first relation group's count and a
        // dimension object as its first relation.
        skip_tail_handle(r, DIM_HANDLE_TAIL)?;
        return Ok(V::from(p));
    }
    if r.st.sk.dimlast() {
        for l2 in [32_usize, 34] {
            let w = r.pu16(r.p + l2)?;
            let w2 = r.pu16(r.p + l2 + 2)?;
            if 0 < w && w < 4096 && (w2 == 0xffff || known_tag(r, w2)) {
                r.skip(l2);
                return Ok(V::from(p));
            }
        }
    }
    if let Some(l2) = DIM_TAIL_LENGTHS
        .into_iter()
        .find(|&l2| isdim(r, r.p + l2).unwrap_or(false))
    {
        let count_at = l2.checked_sub(2).filter(|&l1| {
            DIM_TAIL_LENGTHS.contains(&l1)
                && r.pu16(r.p + l1).is_ok_and(|n| n != 0 && n < 4096)
                && r.zeros(r.p + l1 - DIM_COUNT_LEAD_ZEROS, DIM_COUNT_LEAD_ZEROS)
        });
        // The next dimension follows the tail, or the next relation group's count and that
        // group's first dimension.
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
        let w = r.pu16(r.p + l2)?;
        if known_tag(r, w) || (w == 0xffff && r.eq(r.p + l2 + 2, &[1, 0])) {
            l = l2;
            break;
        }
    }
    r.skip(l);
    Ok(V::from(p))
}

/// The bytes of a dimension tail's three u16 and u16 `0` before its third handle.
const DIM_TAIL_WORDS: usize = 8;
/// The most zero bytes between a dimension tail's third handle and the next dimension.
const DIM_TAIL_HANDLE_ZEROS: usize = 64;

/// The end of a dimension tail whose three u16 and u16 `0` are followed by a third handle
/// object (declared or tagged) and zero bytes up to the next dimension.
fn tail_handle_end(r: &Reader<'_>) -> Res<Option<usize>> {
    let at = r.p + DIM_TAIL_WORDS;
    if !r.zeros(at - 2, 2) || !objat(r, at) {
        return Ok(None);
    }
    let body_end = if r.pu16(at)? == 0xffff {
        let len = usize::from(r.pu16(at + 4)?);
        if !r.slice(at + 6, len).ends_with(b"Handle") {
            return Ok(None);
        }
        at + 6 + len + HANDLE_BODY
    } else if r.tagged_class_at(at).is_some_and(|c| c.ends_with("Handle")) {
        at + 2 + HANDLE_BODY
    } else {
        return Ok(None);
    };
    for z in 0..=DIM_TAIL_HANDLE_ZEROS {
        if !r.zeros(body_end, z) {
            break;
        }
        if isdim(r, body_end + z)? {
            return Ok(Some(body_end + z));
        }
    }
    Ok(None)
}

/// Moves past a dimension's `len`-byte tail; a handle object at its start (an arc length
/// dimension's third handle) is read as an object.
fn skip_tail_handle(r: &mut Reader<'_>, len: usize) -> Res<()> {
    let end = r.p + len;
    if r.tagged_class_at(r.p)
        .is_some_and(|c| c.ends_with("Handle"))
    {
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

/// `sgValG3Dim` (`valg3dim`).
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
    let w2 = r.pu16(r.p + 2)?;
    let dimish = r
        .known
        .get(&u32::from(w2 & 0x7fff))
        .is_some_and(|c| c.ends_with("Dim") || c.ends_with("Dist"));
    if r.st.sk.dimlast() && 0 < w && w < 4096 && (w2 == 0xffff || (w2 & 0x8000 != 0 && dimish)) {
        return Ok(V::from(p));
    }
    r.u16()?;
    Ok(V::from(p))
}

/// `sgCircularPattCntDim`, `sgLinearPattCntDim` (`pattcntdim`).
pub(crate) fn pattcntdim(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "dim u32 0")?;
    Ok(V::from(r.obj(None)?))
}

/// `sgOffsetDim`, `sgSkOffsetDim` (`offsetdim`).
pub(crate) fn offsetdim(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "dim u32 0")?;
    r.st.core.offdim.push(2);
    let res = r.obj(None);
    r.st.core.offdim.pop();
    Ok(V::from(res?))
}

/// `suObList`, `suObArray`, `bentRefArr`, `moHemEdgeChain_c`,
/// `cptsSplineList_c`, `modifSplineList_c` (`oblist`).
pub(crate) fn oblist(r: &mut Reader<'_>) -> Res<V> {
    let mut n = u32::from(r.u16()?);
    if n == 0xffff {
        n = r.u32()?;
    }
    let trailers = r.st.sk.body_list();
    r.st.sk.set_body_list(false);
    let mut out = r.object_list_storage(n)?;
    let fillet = r.starts_fillet_list();
    for item in &mut out {
        let at = r.p;
        let member = r.ptr(None)?;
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

/// The most identifiers a cut list body's selector lists.
const BODY_SELECTOR_MAX: u32 = 64;

/// Whether a cut list body's selector stands at `at`: a u32 count from one
/// to `BODY_SELECTOR_MAX`, that many identifiers and i32 `-1`.
pub(crate) fn body_selector_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at)
        .ok()
        .filter(|n| (1..=BODY_SELECTOR_MAX).contains(n))
        .and_then(|n| usize::try_from(n).ok())
        .is_some_and(|n| r.ffs(at + 4 + 4 * n, 4))
}

/// The bytes from a plane reference's time stamp to its box after a
/// three-handle run, u32 `0`, the version and twelve zero bytes.
const PLANE_BOX_THREE_LEAD: usize = 62;

/// `moCompRefPlane_c` (`comprefplane`).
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
    if fid == 0xffff_ffff && r.pu16(r.p).is_ok_and(|w| w != 0 && w & 0x8000 == 0) {
        // A back-reference to a plane written before, then the plane's frame.
        let pl = r.ptr(None)?;
        if r.zeros(r.p, 4) && r.byte(r.p + 4)? <= 1 {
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
            && r.byte(r.p + 4)? <= 1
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
    let box_lead = if r.eq(
        r.p + plane_box_9000::SENTINELS,
        &plane_box_9000::SENTINELS_VALUE,
    ) && r
        .pu32(r.p + plane_box_9000::ZERO)
        .is_ok_and(|zero| zero == plane_box_9000::ZERO_VALUE)
    {
        PLANE_BOX_LEADS
            .into_iter()
            .find(|&lead| box_plane_at(r, r.p + lead).unwrap_or(false))
            .or_else(|| {
                (before_handle_gap(r)
                    && is_handle_block_version(r, r.p + plane_box_9000::VERSION)
                    && box_plane_at(r, r.p + plane_box_9000::LEN).unwrap_or(false))
                .then_some(plane_box_9000::LEN)
            })
    } else if !r.eq(r.p + 30, &m3())
        && r.zeros(r.p + 42, 4)
        && isver(r, r.p + 46)
        && box_plane_at(r, r.p + PLANE_BOX_VALUED_LEAD)?
    {
        Some(PLANE_BOX_VALUED_LEAD)
    } else if r.eq(r.p + 30, &m3())
        && r.zeros(r.p + 42, 4)
        && isver(r, r.p + 46)
        && r.zeros(r.p + 50, 12)
        && box_plane_at(r, r.p + PLANE_BOX_THREE_LEAD)?
    {
        Some(PLANE_BOX_THREE_LEAD)
    } else if r.eq(r.p + 30, &m3())
        && r.zeros(r.p + 42, 4)
        && isver(r, r.p + 46)
        && r.zeros(r.p + 50, 12)
        && r.ffs(r.p + PLANE_BOX_THREE_LEAD, 4)
        && box_plane_at(r, r.p + PLANE_BOX_THREE_LEAD + 4)?
    {
        // An end target's plane: i32 `-1` after the twelve zero bytes.
        Some(PLANE_BOX_THREE_LEAD + 4)
    } else if r.eq(r.p, &[0, 0, 1, 0]) || (r.zeros(r.p, 4) && r.eq(r.p + 4, &[0, 0, 1, 0])) {
        context_plane_box_lead(r)
    } else {
        None
    };
    if let Some(lead) = box_lead {
        let end = r.p + lead;
        if let Some(chain) =
            (r.p..end).find(|&q| isclass(r, q, &["moContextChainComponent_c"]).unwrap_or(false))
        {
            // An in-context plane's fields hold a component chain, whose objects take map indices.
            r.p = chain;
            r.jump(end)?;
        } else {
            r.p = end;
        }
        let bx = f64s(r, 4)?;
        let pn = f64s(r, 6)?;
        let fl = r.u8()?;
        if fl > 1 {
            return Err(bad("box plane flag"));
        }
        f64s(r, if fl != 0 { 12 } else { 3 })?;
        if r.f64()? != 1.0 {
            return Err(bad("box plane scale"));
        }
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
        let mut z = 0;
        while z < PLANE_BOX_TAIL_REACH && r.zeros(r.p + z, 1) {
            z += 1;
        }
        if z > 0 && !objat(r, r.p + z) && objat(r, r.p + z - 1) {
            // The next object's tag opens with a zero byte.
            z -= 1;
        }
        let offset_lead = if r.ver.is_none_or(|v| v >= 16000) {
            END_OFFSET_LEAD
        } else {
            0
        };
        if objat(r, r.p + z)
            || r.p + z == r.len()
            || (r.pu16(r.p + z).is_ok_and(|n| n != 0) && r.eq(r.p + z + 2, &[0xff, 0xfe, 0xff]))
        {
            // Zero bytes before the next object, or before a counted list of names.
            r.skip(z);
        } else if r.st.end_target
            && z >= offset_lead
            && r.pf64(r.p + z).is_ok_and(|v| v.is_finite() && v != 0.0)
            && r.zeros(r.p + z + 8, 4)
            && objat(r, r.p + z + 12)
        {
            // The end condition's offset fields follow the zero bytes.
            r.skip(z - offset_lead);
        } else if r
            .pu16(r.p + z)
            .is_ok_and(|n| (1..=PLANE_TAIL_COUNT_MAX).contains(&n))
            && objat(r, r.p + z + 2)
        {
            r.skip(z + 2);
        } else if let Some(n) = (1..=PLANE_TAIL_WORDS).find(|&n| {
            (0..n).all(|i| {
                r.pu32(r.p + z + 4 * i)
                    .is_ok_and(|w| w <= PLANE_TAIL_WORDS_MAX)
            }) && !r.zeros(r.p + z, 4)
                && objat(r, r.p + z + 4 * n)
        }) {
            // Up to four u32 words before the next object.
            r.skip(z + 4 * n);
        } else if r.byte(r.p)? <= 1 && objat(r, r.p + PLANE_BOX_VALUES_TAIL) {
            r.skip(1);
            f64s(r, 9)?;
            r.skip(1);
        } else if let Some(end) = plane_count_value_tail(r, r.p + z)? {
            // A small u32, an f64 and zero bytes up to the next object.
            r.p = end;
        } else if let Some(end) = plane_value_pair_tail(r, r.p) {
            // Zero bytes, two f64 and zero bytes up to the next object.
            r.p = end;
        } else if z >= 4
            && r.st.sk.uptoface_target()
            && super::endspec::uptoface_tail_at(r, r.p + z)
            && objat(r, r.p + z + super::endspec::UPTOFACE_TAIL)
        {
            // An up-to-face target's plane: the block's u32 `0` and its tail follow.
            r.skip(z - 4);
        } else if let Some(end) = plane_flag_value_tail(r, r.p + z) {
            // Byte `1`, two zero bytes, an f64 and zero bytes up to the next
            // object.
            r.p = end;
        } else if let Some(end) = (r.p + z..r.p + z + PLANE_FLAG_TAIL_REACH)
            .find(|&q| objat(r, q) && r.slice(r.p + z, q - r.p - z).iter().all(|&b| b <= 1))
        {
            // Flag bytes `0` and `1` up to the next object.
            r.p = end;
        } else if r.st.core.framed {
            // The plane's zero bytes; the framed block's scan reads the owner's values after them.
            r.skip(z);
        } else if let Some(z) = (MATE_TAIL_GAP..=PLANE_TAIL_ZEROS)
            .find(|&z| r.st.mate && r.zeros(r.p, z) && r.eq(r.p + z, &MATE_TAIL_STRINGS))
        {
            // Zero bytes up to the mate's sixteen bytes and its two empty strings.
            r.skip(z - MATE_TAIL_GAP);
        } else if r.zeros(r.p, value_tail::LEN) && objat(r, r.p + value_tail::LEN) {
            // The plane's zero bytes run past the zero-byte scan to the next object.
            r.skip(value_tail::LEN);
        } else if plane_value_tail_at(r, r.p) {
            // Eleven f64 values and a zero byte before the next object, which no field counts.
            r.layout_assumptions
                .push(PLANE_VALUE_TAIL_ASSUMED.to_owned());
            r.skip(value_tail::LEN);
        } else if let Some(end) = context_frame_tail_end(r, r.p) {
            r.p = end;
            if super::refs::hop_at(r, r.p + 2) {
                // The identity hops of the plane's faces and edges, then zero bytes.
                for _ in 0..2 {
                    let count = r.u16()?;
                    if count > CONTEXT_FRAME_HOPS {
                        return Err(bad(format!("box plane hop count at +{}", r.p)));
                    }
                    super::feature::ptrs(r, usize::from(count))?;
                }
                let Some(zeros) =
                    (0..=CONTEXT_FRAME_TAIL_ZEROS).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z))
                else {
                    return Err(bad(format!("box plane hop tail at +{}", r.p)));
                };
                r.skip(zeros);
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
    if r.eq(r.p + 30, &m3())
        && (r.st.sk.mirror() || (r.ffs(r.p + 62, 4) && !r.eq(r.p + 66, &[0, 0])))
    {
        r.expect_bytes(&[0, 0], "plane u16 0")?;
        r.u32()?;
        r.u16()?;
        r.expect_bytes(&[0, 0], "mirror plane null")?;
        r.skip(20);
        r.expect_bytes(&m3(), "mirror plane -12345")?;
        if r.u32()? > MIRROR_PLANE_WORD_MAX {
            return Err(bad("mirror plane word after -12345"));
        }
        r.u32()?;
        if r.ffs(r.p + 12, 4) {
            r.expect_bytes(&zeros12_then(&[0xff; 4]), "mirror plane -1")?;
        } else {
            r.expect_zeros(12, "mirror plane face form zero bytes")?;
        }
        for _ in 0..4 {
            r.f64()?;
        }
        let pn = f64s(r, 6)?;
        let fl = r.u8()?;
        if fl > 1 {
            return Err(bad("mirror plane flag"));
        }
        for _ in 0..if fl != 0 { 12 } else { 3 } {
            r.f64()?;
        }
        if r.f64()? != 1.0 {
            return Err(bad("mirror plane scale"));
        }
        r.expect_zeros(21, "mirror plane 21 zero")?;
        if let Some(k) =
            (1..=MIRROR_PLANE_PAD).find(|&k| r.st.mate && r.zeros(r.p, k) && objat(r, r.p + k))
        {
            // In a mate, further zero bytes up to the next object.
            r.skip(k);
        }
        if let Some(q) = (r.p..r.p + MIRROR_PLANE_VALUES).find(|&q| {
            r.st.mate && r.eq(q, &MATE_TAIL_STRINGS) && r.zeros(q - MATE_TAIL_GAP, MATE_TAIL_GAP)
        }) {
            // In a mate, further values up to the mate's sixteen bytes and two strings.
            r.p = q - MATE_TAIL_GAP;
        }
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("ts", V::from(ts)),
            ("mirror", pn),
        ]));
    }
    if r.eq(r.p + 30, &m3())
        || (r.eq(r.p + 30, &M12345[..8]) && r.zeros(r.p + 38, 4) && r.zeros(r.p + 46, 18))
        || (r.zeros(r.p + 42, 4) && isver(r, r.p + 46) && r.ffs(r.p + 62, 4))
    {
        r.expect_bytes(&[0, 0], "plane u16 0")?;
        let outer = std::mem::replace(&mut r.st.reference.plane_tail, true);
        let t = cseh_tail(r, false);
        r.st.reference.plane_tail = outer;
        let t = t?;
        if box_plane_at(r, r.p)? {
            let plane = box_plane(r)?;
            while r.p < r.len() && r.zeros(r.p, 1) && !objat(r, r.p) {
                r.skip(1);
            }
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
    if referenced_frame_at(r, r.p)? {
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
    if r.pu16(r.p)? <= 1 && isclass(r, r.p + 2, &["moContextChainComponent_c"])? {
        // u16 `1` (or `0`) and the plane's context chain.
        r.skip(2);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        if r.zeros(r.p, 12) && r.ffs(r.p + 12, 4) {
            r.skip(16);
        }
        let backed_up = r
            .tagged_class_at(r.p + 2)
            .is_some_and(|class| class.ends_with("BackedUpData_c"));
        if r.zeros(r.p, 2) && backed_up {
            // u16 `0`, the plane's backed-up geometry, zero bytes and its name.
            r.skip(2);
            let backup = r.ptr(None)?;
            let Some(z) = (0..=CONTEXT_PLANE_NAME_LEAD)
                .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
            else {
                return Err(bad(format!("in-context plane name at +{}", r.p)));
            };
            r.skip(z);
            let name = r.cstring()?;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("ts", V::from(ts)),
                ("plane", V::from(plane)),
                ("backup", V::from(backup)),
                ("name", V::Str(name)),
            ]));
        }
        for _ in 0..10 {
            r.f64()?;
        }
        let fl = r.u8()?;
        if fl > 1 {
            return Err(bad(format!("plane flag at +{}", r.p)));
        }
        for _ in 0..if fl != 0 { 12 } else { 3 } {
            r.f64()?;
        }
        if r.f64()? != 1.0 {
            return Err(bad(format!("plane scale at +{}", r.p)));
        }
        if r.zeros(r.p, CONTEXT_PLANE_SHORT_TAIL) && objat(r, r.p + CONTEXT_PLANE_SHORT_TAIL) {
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
            r.skip(z + 4);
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

/// The most zero bytes between an in-context plane's backed-up geometry and its name.
const CONTEXT_PLANE_NAME_LEAD: usize = 16;
/// The zero bytes that end an in-context plane before the next object.
const CONTEXT_PLANE_SHORT_TAIL: usize = 25;

/// The bytes from a plane's identifier to its box when its handle block
/// holds two `-12345` words: with and without a version word.
const PLANE_BOX_LEADS: [usize; 2] = [54, 52];
/// A box-form plane frame: four f64 (the box), a point and a normal, a flag
/// byte, three or twelve f64 and f64 `1`; returns the point and normal.
pub(crate) fn box_plane(r: &mut Reader<'_>) -> Res<V> {
    f64s(r, 4)?;
    let pn = f64s(r, 6)?;
    let fl = r.u8()?;
    if fl > 1 {
        return Err(bad("box plane flag"));
    }
    f64s(r, if fl != 0 { 12 } else { 3 })?;
    if r.f64()? != 1.0 {
        return Err(bad("box plane scale"));
    }
    Ok(pn)
}

/// The vector of `frame`, a point and a unit vector.
pub(crate) fn frame_vector(frame: &V) -> Option<[f64; 3]> {
    let V::List(values) = frame else {
        return None;
    };
    let [_, _, _, V::F(x), V::F(y), V::F(z)] = values.as_slice() else {
        return None;
    };
    Some([*x, *y, *z])
}

/// The unit direction of the line whose handle block starts within
/// [`PLANE_LINE_REACH`] bytes, before any object, and where the line's
/// range, point and direction end.
pub(crate) fn line_after_handle(r: &Reader<'_>) -> Option<([f64; 3], usize)> {
    let run = (r.p..r.p + PLANE_LINE_REACH).find(|&q| {
        r.eq(q, &M12345)
            && r.zeros(q + 12, 4)
            && isver(r, q + 16)
            && r.zeros(q + 20, 12)
            && r.ffs(q + 32, 4)
    })?;
    let at = run + PLANE_LINE_HANDLE;
    let value = |index: usize| {
        r.pf64(at + 8 * index)
            .ok()
            .filter(|value| value.is_finite())
    };
    let line = [value(5)?, value(6)?, value(7)?];
    let length = line.iter().map(|value| value * value).sum::<f64>();
    ((length - 1.0).abs() <= EPS_UNIT_LINE).then_some((line, at + LINE_RANGE_AND_FRAME))
}

/// The bytes of a line's range (two f64), point and direction.
const LINE_RANGE_AND_FRAME: usize = 64;
/// The largest departure of a line direction's squared length from `1`.
const EPS_UNIT_LINE: f64 = 1.0e-9;

/// Where a box-form plane starts when its handle block holds three values in
/// place of the i32 `-12345` run.
const PLANE_BOX_VALUED_LEAD: usize = 66;

/// How far an in-context plane's handle block can follow its time stamp.
const PLANE_CONTEXT_REACH: usize = 128;

/// The bytes of a box-form plane's box, point and normal.
const PLANE_BOX_FRAME: usize = 80;

/// The largest magnitude of a box-form plane's box value.
const PLANE_BOX_LIMIT: f64 = 1.0e6;

/// Whether a box-form plane frame starts at `at`: four non-zero box values,
/// its flag byte after the box, point and normal, and f64 `1` after the
/// flag's f64 values.
/// The bytes from the reader's position to the box of an in-context plane: fields up to a
/// handle block with three values, u32 `0`, the version and twelve zero bytes, then the box, or
/// i32 `-1` and the box in a derived part.
pub(crate) fn context_plane_box_lead(r: &Reader<'_>) -> Option<usize> {
    (r.p..r.p + PLANE_CONTEXT_REACH).find_map(|q| {
        if !(r.zeros(q + 12, 4) && isver(r, q + 16) && r.zeros(q + 20, 12)) {
            return None;
        }
        if box_plane_at(r, q + 32).unwrap_or(false) {
            Some(q + 32 - r.p)
        } else if r.ffs(q + 32, 4) && box_plane_at(r, q + 36).unwrap_or(false) {
            Some(q + 36 - r.p)
        } else {
            None
        }
    })
}

pub(crate) fn box_plane_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let flag = at + PLANE_BOX_FRAME;
    if flag >= r.len() || r.byte(flag)? > 1 {
        return Ok(false);
    }
    for i in 0..4 {
        let value = r.pf64(at + 8 * i)?;
        if !value.is_finite() || value == 0.0 || value.abs() > PLANE_BOX_LIMIT {
            return Ok(false);
        }
    }
    let scale = flag + 1 + 8 * if r.byte(flag)? != 0 { 12 } else { 3 };
    Ok(r.eq(scale, &1.0_f64.to_le_bytes()))
}
/// The bytes a mate skips after its selections before its two strings.
const MATE_TAIL_GAP: usize = 16;
/// Two empty Unicode `CString`s.
const MATE_TAIL_STRINGS: [u8; 8] = [0xff, 0xfe, 0xff, 0, 0xff, 0xfe, 0xff, 0];
/// How far further values of a mate's mirror plane can run before the mate's tail.
const MIRROR_PLANE_VALUES: usize = 96;
/// The largest u32 after a mirror plane's -12345 run (`0`, or `2` in a mate).
const MIRROR_PLANE_WORD_MAX: u32 = 2;
/// The most zero bytes after a mirror plane's twenty-one before the next object.
const MIRROR_PLANE_PAD: usize = 8;
/// A box-form plane's tail of a byte, nine f64 and a byte.
const PLANE_BOX_VALUES_TAIL: usize = 74;
/// The largest u32 before a box plane tail's single f64.
const PLANE_TAIL_WORD_MAX: u32 = 8;
/// The most zero bytes between that f64 and the next object.
const PLANE_TAIL_ZEROS: usize = 64;

/// The end of a box plane tail at `at`: a small u32, an f64 and zero bytes
/// up to the next object.
fn plane_count_value_tail(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    if !(1..=PLANE_TAIL_WORD_MAX).contains(&r.pu32(at)?) {
        return Ok(None);
    }
    let from = at + 12;
    Ok((0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && objat(r, from + z))
        .map(|z| from + z))
}

/// The end of a box-form plane's tail of zero bytes, two non-zero f64 and
/// zero bytes up to the next object, when one starts at `at`.
fn plane_value_pair_tail(r: &Reader<'_>, at: usize) -> Option<usize> {
    let value = |q: usize| {
        r.pf64(q)
            .is_ok_and(|v| (PLANE_VALUE_MIN..=PLANE_VALUE_MAX).contains(&v.abs()))
    };
    let q =
        (at..at + PLANE_TAIL_ZEROS).find(|&q| r.zeros(at, q - at) && value(q) && value(q + 8))?;
    let from = q + 16;
    (0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && objat(r, from + z))
        .map(|z| from + z)
}

/// The bytes of an end condition's u32 before its offset.
const END_OFFSET_LEAD: usize = 4;

/// The largest u16 count a box-form plane's tail writes before the next
/// object.
const PLANE_TAIL_COUNT_MAX: u16 = 16;
/// The most u32 words a box plane's tail writes before the next object.
const PLANE_TAIL_WORDS: usize = 4;
/// The largest of those words.
const PLANE_TAIL_WORDS_MAX: u32 = 0x1_0000;
/// The smallest magnitude a value of a plane's tail is read with.
const PLANE_VALUE_MIN: f64 = 1.0e-9;
/// The largest magnitude of such a value.
const PLANE_VALUE_MAX: f64 = 1.0e6;

/// The end of a box-form plane's tail of byte `1`, two zero bytes, an f64
/// and zero bytes up to the next object, when one starts at `at`.
fn plane_flag_value_tail(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &[1, 0, 0]) || !r.pf64(at + 3).is_ok_and(|v| v.is_finite() && v != 0.0) {
        return None;
    }
    let from = at + 11;
    (0..=PLANE_TAIL_ZEROS)
        .find(|&z| r.zeros(from, z) && objat(r, from + z))
        .map(|z| from + z)
        .or_else(|| {
            // A u32 `1` among the zero bytes.
            (0..=PLANE_TAIL_ZEROS).find_map(|z| {
                let word = from + z;
                (r.zeros(from, z) && r.eq(word, &[1, 0, 0, 0]))
                    .then(|| {
                        (0..=PLANE_FLAG_TAIL_REACH).find(|&t| {
                            r.zeros(word + 4, t)
                                && objat(r, word + 4 + t)
                                && !false_context_tag_at(r, word + 4 + t)
                        })
                    })
                    .flatten()
                    .map(|t| word + 4 + t)
            })
        })
}

/// The zero bytes before the second frame of an in-context box plane's tail.
const CONTEXT_FRAME_LEAD: usize = 31;
/// The zero bytes between that frame's lead byte `1` and its flag byte.
const CONTEXT_FRAME_GAP: usize = 15;
/// The most zero bytes after the trailer's last u32 before the next object.
const CONTEXT_FRAME_TAIL_ZEROS: usize = 12;

/// The largest last u32 of that trailer.
const CONTEXT_FRAME_WORD_MAX: u32 = 8;
/// The most identity hops in each list after that trailer.
const CONTEXT_FRAME_HOPS: u16 = 256;

/// Where an in-context box plane's tail ends: 31 zero bytes, byte `1`, fifteen zero bytes, a frame
/// (a flag byte, twelve f64 or three, f64 `1`), three zero bytes, a u32 kind, i32 `-1`, u32 `0`
/// and an identifier, then a small u16 before a contour chooser, or a small u32 and zero bytes
/// before the next object or the identity hop lists. A second frame can follow the first: a zero
/// byte, u16 `1`, the frame and one zero byte in place of the three.
fn context_frame_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let flag_at = at + CONTEXT_FRAME_LEAD + 1 + CONTEXT_FRAME_GAP;
    if !(r.zeros(at, CONTEXT_FRAME_LEAD)
        && r.byte(at + CONTEXT_FRAME_LEAD).ok()? == 1
        && r.zeros(at + CONTEXT_FRAME_LEAD + 1, CONTEXT_FRAME_GAP))
    {
        return None;
    }
    let flag = r.byte(flag_at).ok()?;
    if flag > 1 {
        return None;
    }
    let scale = flag_at + 1 + 8 * if flag == 1 { 12 } else { 3 };
    if r.pf64(scale).ok()? != 1.0 {
        return None;
    }
    let words = if r.eq(scale + 8, &[0, 1, 0]) {
        // A second frame, then a zero byte.
        let flag = r.byte(scale + 8 + 3).ok().filter(|&flag| flag <= 1)?;
        let second = scale + 8 + 4 + 8 * if flag == 1 { 12 } else { 3 };
        if r.pf64(second).ok()? != 1.0 || !r.zeros(second + 8, 1) {
            return None;
        }
        second + 8 + 1
    } else if r.zeros(scale + 8, 3) {
        scale + 8 + 3
    } else {
        return None;
    };
    if !(r.pu32(words).ok()? <= 8 && r.ffs(words + 4, 4) && r.zeros(words + 8, 4)) {
        return None;
    }
    let after = words + 16;
    if r.pu16(after)
        .is_ok_and(|n| (1..=CONTEXT_FRAME_WORD_MAX).contains(&u32::from(n)))
        && objat(r, after + 2)
    {
        return Some(after + 2);
    }
    if r.pu32(after).ok()? > CONTEXT_FRAME_WORD_MAX {
        return None;
    }
    if r.pu16(after + 4)
        .is_ok_and(|n| (1..=CONTEXT_FRAME_HOPS).contains(&n))
        && super::refs::hop_at(r, after + 6)
    {
        return Some(after + 4);
    }
    (0..=CONTEXT_FRAME_TAIL_ZEROS)
        .find(|&z| r.zeros(after + 4, z) && objat(r, after + 4 + z))
        .map(|z| after + 4 + z)
}

/// Whether the tag at `at` reads as a `moContextChainComponent_c` only because its first byte is a
/// zero byte before the tag of an object at `at + 1`.
fn false_context_tag_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 1)
        && r.tagged_class_at(at)
            .is_some_and(|c| &**c == "moContextChainComponent_c")
        && objat(r, at + 1)
}

/// The most zero bytes before the u32 `1` that can end an in-context plane before the next object.
const CONTEXT_PLANE_WORD_LEAD: usize = 40;

/// The zero bytes before the u32 `1` that can end an in-context plane when the next object follows
/// that word at once.
fn context_plane_word_end(r: &Reader<'_>) -> Option<usize> {
    (0..=CONTEXT_PLANE_WORD_LEAD)
        .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[1, 0, 0, 0]) && objat(r, r.p + z + 4))
}

/// The most flag bytes after a box-form plane's zero bytes.
const PLANE_FLAG_TAIL_REACH: usize = 16;
/// The most zero bytes after a box-form plane's scale.
const PLANE_BOX_TAIL_REACH: usize = 64;

/// The values of a box-form plane's value tail, from the layout record.
const PLANE_VALUE_TAIL_VALUES: usize = value_tail::ZERO / 8;

/// The count that no field of a box-form plane states.
const PLANE_VALUE_TAIL_ASSUMED: &str =
    "a box-form plane writes eleven f64 values and a zero byte after its frame, and no field states how many values follow";

/// Whether a box-form plane's value tail stands at `at`: one value of at least
/// [`PLANE_VALUE_MIN`], every value within the plane's value range, and the next
/// object at once behind the zero byte.
fn plane_value_tail_at(r: &Reader<'_>, at: usize) -> bool {
    let mut valued = false;
    (0..PLANE_VALUE_TAIL_VALUES).all(|i| {
        r.pf64(at + 8 * i).is_ok_and(|v| {
            let magnitude = v.abs();
            valued |= magnitude >= PLANE_VALUE_MIN;
            v.is_finite() && magnitude <= PLANE_VALUE_MAX
        })
    }) && valued
        && r.zeros(at + value_tail::ZERO, 1)
        && objat(r, at + value_tail::LEN)
}

/// The bytes before a plane's second frame.
const SECOND_FRAME_LEAD: [u8; 3] = [0, 1, 0];

/// Whether a second frame starts at `at`: `00 01 00`, a flag byte and its
/// f64 values, then f64 `1`.
fn second_frame_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let flag = at + SECOND_FRAME_LEAD.len();
    if !r.eq(at, &SECOND_FRAME_LEAD) || flag >= r.len() || r.byte(flag)? > 1 {
        return Ok(false);
    }
    let scale = flag + 1 + 8 * if r.byte(flag)? != 0 { 12 } else { 3 };
    Ok(r.eq(scale, &1.0_f64.to_le_bytes()))
}

/// Whether a back-reference to a plane, a u32 and a plane frame (a flag byte,
/// twelve or three f64 and f64 `1`) start at `at`.
fn referenced_frame_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let w = r.pu16(at)?;
    let flag = at + 6;
    if w == 0 || w & 0x8000 != 0 || flag >= r.len() || r.byte(flag)? > 1 {
        return Ok(false);
    }
    let scale = flag + 1 + 8 * if r.byte(flag)? != 0 { 12 } else { 3 };
    Ok(r.eq(scale, &1.0_f64.to_le_bytes()))
}

/// Whether a plane frame (a flag byte `0` or `1`, three or twelve f64 and f64 `1`) starts at `at`.
fn frame_scale_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(flag) = r.byte(at) else {
        return false;
    };
    flag <= 1
        && r.eq(
            at + 1 + 8 * if flag != 0 { 12 } else { 3 },
            &1.0_f64.to_le_bytes(),
        )
}

/// `planeframe`: a plane's frame and trailer.
pub(crate) fn planeframe(r: &mut Reader<'_>, short: bool) -> Res<V> {
    if r.eq(r.p, &[1, 0, 0, 0])
        && super::feature::component_transform::component_transforms_at(r, r.p)
    {
        // A transform head (u32 `1` and words), the component transforms and the face geometry.
        return super::feature::component_transform::component_transforms(r);
    }
    if r.eq(r.p, &[1, 0]) && !frame_scale_at(r, r.p) && frame_scale_at(r, r.p + 2) {
        // u16 `1` before the flag byte, as the second frame writes it.
        r.skip(2);
    }
    let fl = r.u8()?;
    if fl > 1 {
        return Err(bad(format!("plane flag at +{}", r.p)));
    }
    for _ in 0..if fl != 0 { 12 } else { 3 } {
        r.f64()?;
    }
    let scale = r.f64()?;
    if scale != 1.0 {
        return Err(bad(format!("plane scale at {}", r.p)));
    }
    if second_frame_at(r, r.p)? {
        r.skip(SECOND_FRAME_LEAD.len());
        return planeframe(r, short);
    }
    planetrailer(r, short)?;
    Ok(V::None)
}

/// The u32 with which a short plane trailer can end before its owner block's zero bytes.
const PLANE_TRAILER_BLOCK_WORD: u32 = 3;
/// Those zero bytes.
const PLANE_TRAILER_BLOCK_ZEROS: usize = 16;

/// How far a plane's in-context face geometry reaches after its frames.
const PLANE_FACE_REACH: usize = 700;

/// `planetrailer`.
fn planetrailer(reader: &mut Reader<'_>, short: bool) -> Res<()> {
    let at = reader.p;
    if reader.zeros(at, 8)
        && !matches!(reader.byte(at + 1)?, 2..=4)
        && !matches!(reader.byte(at + 3)?, 2..=4)
    {
        // An f64 and the in-context face's geometry up to its trailer or the next object.
        reader.skip(8);
        if super::feature::geo_end_found(reader, reader.p, reader.p + PLANE_FACE_REACH) {
            super::feature::geo_frame(reader, PLANE_FACE_REACH)?;
        } else {
            let Some(next) = super::feature::next_object_tag(reader, reader.p)? else {
                return Err(bad(format!("plane face geometry at +{}", reader.p)));
            };
            reader.p = next;
        }
        return Ok(());
    }
    if let Some(lead) = [1_usize, 3].into_iter().find(|&lead| {
        reader.zeros(at, lead)
            && reader
                .byte(at + lead)
                .is_ok_and(|kind| matches!(kind, 2..=4))
            && reader.zeros(at + lead + 1, 1)
            && objat(reader, at + lead + 2)
    }) {
        // One or three zero bytes, the kind byte and a zero byte before the next object.
        reader.skip(lead + 2);
        return Ok(());
    }
    let zeros_ = if matches!(reader.byte(at + 1)?, 2..=4) && reader.zeros(at + 2, 3) {
        1
    } else {
        3
    };
    if !reader.zeros(at, zeros_)
        || !matches!(reader.byte(at + zeros_)?, 2..=4)
        || !reader.zeros(at + zeros_ + 1, 3)
    {
        return Err(bad(format!("plane trailer at +{}", reader.p)));
    }
    reader.skip(zeros_ + 16);
    if short {
        if reader.zeros(reader.p, 12) {
            reader.skip(12);
            return Ok(());
        }
        reader.u32()?;
        if (1..=CONTOUR_HOP_LIMIT).contains(&reader.pu16(reader.p)?) && objat(reader, reader.p + 2)
        {
            for _ in 0..2 {
                let count = reader.u16()?;
                for _ in 0..count {
                    reader.ptr(None)?;
                }
            }
            if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
                reader.skip(4);
            }
            return Ok(());
        }
        if reader.pu32(reader.p - 4)? == PLANE_TRAILER_BLOCK_WORD
            && reader.zeros(reader.p, PLANE_TRAILER_BLOCK_ZEROS)
        {
            // The trailer ends at its u32 `3` before the owner block's zero bytes.
            return Ok(());
        }
        if reader.zeros(reader.p, 4) && objat(reader, reader.p + 4) {
            // u32 `0` and the next object, with no u32 `1`.
            reader.skip(4);
            return Ok(());
        }
        reader.expect_bytes(&[0, 0, 0, 0, 1, 0, 0, 0], "plane trailer 0 1")?;
        return Ok(());
    }
    if isclass(reader, reader.p + 2, &["moContourChooser_c"])? {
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
    let word = reader.pu16(reader.p + 2)?;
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
            if zeros0(reader, reader.p, zeros_) && objat(reader, reader.p + zeros_) {
                reader.skip(zeros_);
                return Ok(());
            }
        }
        // A block definition's identity (a 16-byte GUID and a u32) stands before the zero bytes.
        for zeros_ in BLOCK_DEFINITION_ZEROS {
            let at = reader.p + block_identity::LEN;
            if zeros0(reader, at, zeros_) && objat(reader, at + zeros_) {
                reader.skip(block_identity::LEN + zeros_);
                return Ok(());
            }
        }
        if closing_back_reference_ends_stream(reader) {
            reader.layout_assumptions.push(
                "plane trailer: assume the closing back-reference ends the stream".to_owned(),
            );
            reader.ptr(None)?;
            if reader.zeros(reader.p, 4) && reader.p + 4 == reader.len() {
                reader.skip(4);
            }
            return Ok(());
        }
    }
    if !nok && count + mask != 0 && objat(reader, reader.p) {
        return Ok(());
    }
    if reader
        .pu16(reader.p)
        .is_ok_and(|w| w != 0 && w & 0x8000 == 0 && w != 0x7fff)
        && objat(reader, reader.p + 2)
    {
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
    r.pu16(r.p)
        .is_ok_and(|w| w != 0 && w & 0x8000 == 0 && w != 0x7fff)
        && (r.p + 2 == r.len() || (r.zeros(r.p + 2, 4) && r.p + 6 == r.len()))
}

/// `moSketchRegion_c` (`region`).
pub(crate) fn region(r: &mut Reader<'_>) -> Res<V> {
    let l = r.ptr(None)?;
    let tail_marker = (r.p + 30..r.p + 38).any(|q| {
        (r.eq(q, &[3, 0, 0, 0]) || r.eq(q, &[7, 0, 0, 0])) && r.byte(q + 4).is_ok_and(|b| b <= 1)
    });
    if !r.zeros(r.p, 30) || tail_marker {
        return Ok(V::List(vec![V::from(l), V::List(Vec::new())]));
    }
    r.expect_zeros(30, "region 30 zero")?;
    r.u32()?;
    r.u32()?;
    let mut chains = Vec::new();
    loop {
        let w = r.pu16(r.p)?;
        let isch = (w == 0xffff && r.eq(r.p + 6, b"moSketchChain_c"))
            || r.tagged_class_at(r.p)
                .is_some_and(|c| &**c == "moSketchChain_c");
        if !isch {
            break;
        }
        chains.push(V::from(r.ptr(None)?));
    }
    Ok(V::List(vec![V::from(l), V::List(chains)]))
}

/// The zero bytes before a chain's closing flag word.
const CHAIN_TAIL_ZEROS: usize = 12;
/// The most pairs of u32 a chain counts before those zero bytes.
const CHAIN_PAIRS: u32 = 4096;

/// `moSketchChain_c` (`chain`).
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
    r.u32()?;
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
    r.sketch_chains.push((r.p, ids));
    Ok(V::List(list))
}

/// The most zero bytes before a component profile's point.
const PROFILE_POINT_LEAD: usize = 32;
/// The most zero bytes between that point's two u32 and its f64 `1`.
const PROFILE_POINT_GAP: usize = 32;

/// The start of a component profile's point at the reader's position, the start of its u32 `1`
/// and the end of its f64 `1`, when the next object follows it.
fn comp_profile_point_end(r: &Reader<'_>) -> Option<(usize, usize, usize)> {
    (0..=PROFILE_POINT_LEAD)
        .take_while(|&z| r.zeros(r.p, z))
        .find_map(|z| {
            let at = r.p + z;
            let words = [at + 24, at + 32].into_iter().find(|&w| {
                r.eq(w, &[1, 0, 0, 0])
                    && (at..w)
                        .step_by(8)
                        .all(|q| r.pf64(q).is_ok_and(f64::is_finite))
            })?;
            let gap = words + 8;
            (0..=PROFILE_POINT_GAP)
                .take_while(|&g| r.zeros(gap, g))
                .map(|g| gap + g)
                .find(|&q| r.pf64(q).is_ok_and(|v| v == 1.0) && objat(r, q + 8))
                .map(|scale| (at, words, scale + 8))
        })
}

/// `sgPGMProfileData_c` (`pgmprofile`).
/// The zero bytes that end an offset profile before the sketch's face words.
const OFFSET_PROFILE_SHORT_TAIL: usize = 8;
/// The u32 words that end an offset profile with no offset values.
const OFFSET_PROFILE_WORDS: usize = 3;
/// The largest of those words.
const OFFSET_PROFILE_WORD_MAX: u32 = 2;
/// The most objects an offset profile counts after its loop identifiers.
const OFFSET_BODIES: u32 = 64;

pub(crate) fn pgmprofile(reader: &mut Reader<'_>) -> Res<V> {
    let nl = reader.u16()?;
    for _ in 0..nl {
        reader.ptr(None)?;
    }
    reader.u16()?;
    let distance = reader.f64()?;
    let mut zeros = 0;
    while reader.byte(reader.p + zeros)? == 0 && zeros < 64 {
        zeros += 1;
    }
    let at = reader.p + zeros;
    let count_ = if zeros >= 8 { reader.pu32(at)? } else { 0 };
    let n_width = usize::try_from(count_).map_err(|_| bad("offset count exceeds address space"))?;
    let ok =
        zeros >= 8 && 0 < count_ && count_ < 1000 && reader.pu32(at + 4 + 4 * n_width + 4)? == 0;
    let bodies_at = at + 4 + 4 * n_width + 8;
    let bodies = if zeros >= 8 && 0 < count_ && count_ < 1000 {
        reader.pu32(bodies_at - 4)?
    } else {
        0
    };
    if !ok && (1..=OFFSET_BODIES).contains(&bodies) && objat(reader, bodies_at) {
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
        && reader
            .pu32(reader.p + OFFSET_PROFILE_SHORT_TAIL + 2)
            .is_ok_and(|w| w <= SKETCH_FACE_WORD_MAX)
        && objat(reader, reader.p + OFFSET_PROFILE_SHORT_TAIL + 18)
    {
        // Eight zero bytes, then the sketch's face words and face reference.
        reader.skip(OFFSET_PROFILE_SHORT_TAIL);
        return Ok(V::map([
            ("loops", V::from(nl)),
            ("dist", V::from(distance)),
        ]));
    }
    if !ok {
        if !(0..OFFSET_PROFILE_WORDS).all(|i| {
            reader
                .pu32(reader.p + 4 * i)
                .is_ok_and(|w| w <= OFFSET_PROFILE_WORD_MAX)
        }) {
            return Err(bad(format!("offset profile words at +{}", reader.p)));
        }
        reader.skip(4 * OFFSET_PROFILE_WORDS);
        return Ok(V::map([
            ("loops", V::from(nl)),
            ("dist", V::from(distance)),
        ]));
    }
    reader.skip(zeros + 4);
    for _ in 0..count_ {
        reader.u32()?;
    }
    reader.u32()?;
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

/// `sgPGMLoopOffsetData_c` (`pgmloop`).
pub(crate) fn pgmloop(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    r.u32()?;
    let n = r.u16()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::map([("edges", V::from(n))]))
}

/// The most section handles a sectioned offset edge counts.
const SECTION_HANDLES: u16 = 4096;

/// `sgPGMSectionedOffsetEdgeData_c`: a u32, a u16 count and that many
/// `sgPGMSectionHandles_c` objects.
pub(crate) fn pgmsectioned(r: &mut Reader<'_>) -> Res<V> {
    let edge = r.u32()?;
    let n = r.u16()?;
    if n > SECTION_HANDLES {
        return Err(bad("sectioned offset edge count"));
    }
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::from(edge))
}

/// `sgPGMSectionHandles_c`: a handle object and u32 `0`.
pub(crate) fn pgmsectionhandles(r: &mut Reader<'_>) -> Res<V> {
    let handle = r.ptr(None)?;
    r.expect_zeros(4, "section handles u32 0")?;
    Ok(V::from(handle))
}

/// `sgPGMLoopOffsetEdgeData_c` (`pgmedge`).
pub(crate) fn pgmedge(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.u32()?))
}

/// The f64 values of a temporary axis: a point, a scalar and a unit direction.
const TEMP_AXIS_VALUES: usize = 7;
/// The zero bytes between a temporary axis's values and its name below `swVersion` 15000.
const TEMP_AXIS_NAME_ZEROS_BEFORE_15000: usize = 7;

/// Whether a temporary axis's values start at `at` in a file below `swVersion` 15000: seven
/// finite f64 whose last three are a unit direction, the zero bytes and the name's `CString`.
fn temp_axis_values_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(values) = (0..TEMP_AXIS_VALUES)
        .map(|i| r.pf64(at + 8 * i))
        .collect::<Res<Vec<f64>>>()
    else {
        return false;
    };
    let length = values[4..].iter().map(|v| v * v).sum::<f64>();
    let end = at + 8 * TEMP_AXIS_VALUES;
    values.iter().all(|v| v.is_finite())
        && (length - 1.0).abs() < UNIT_VECTOR_TOLERANCE
        && r.zeros(end, TEMP_AXIS_NAME_ZEROS_BEFORE_15000)
        && r.eq(end + TEMP_AXIS_NAME_ZEROS_BEFORE_15000, &FFFEFF)
}

/// The temporary axis's handle-block end: twelve zero bytes, i32 -1 and
/// eight zero bytes, or twenty or sixteen zero bytes.
fn tempaxis_tail(r: &mut Reader<'_>, what: &str) -> Res<()> {
    if r.ffs(r.p + 12, 4) {
        r.expect_bytes(&zeros12_then(&[0xff; 4]), what)?;
        r.expect_zeros(8, "temp axis 8 zero")
    } else if before_handle_gap(r)
        && r.zeros(r.p, TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000)
        && temp_axis_values_at(r, r.p + TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000)
    {
        // Before 9000, eight zero bytes before the axis values.
        r.skip(TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000);
        Ok(())
    } else if r.zeros(r.p, 16) && !r.zeros(r.p + 16, 8) && !r.zeros(r.p, 20) {
        // Sixteen zero bytes before the axis values.
        r.skip(16);
        Ok(())
    } else {
        r.expect_zeros(20, "temp axis 20 zero")
    }
}

/// The bytes from a component temporary axis's u32 `1` to its -12345 run.
const TEMP_AXIS_RUN_AT: usize = 24;
/// The zero bytes between a component temporary axis's version slot and
/// its axis values.
const TEMP_AXIS_COMPONENT_ZEROS: usize = 20;

/// The length of the two i32 `-12345` handle words of a temporary axis.
const TEMP_AXIS_PAIR_LEN: usize = 8;

/// The `swVersion` whose temporary axis can write [`TEMP_AXIS_COMPONENT_ZEROS`] after its stream
/// address.
const TEMP_AXIS_LONG_ZEROS_VERSION: u32 = 12000;
/// The zero bytes between a temporary axis's stream address and its point.
const TEMP_AXIS_ADDRESS_ZEROS: usize = 16;

/// Those zero bytes in a file whose `swVersion` is below [`HANDLE_GAP_VERSION`].
const TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000: usize = 8;
/// The most zero bytes between a temporary axis's values and the next
/// object, where no name follows the values.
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
    let end = values_end + TEMP_AXIS_HALVES_BLOCK;
    TEMP_AXIS_HALVES_AT
        .into_iter()
        .map(|lead| values_end + lead)
        .find(|&at| {
            r.zeros(values_end, at - values_end)
                && r.pf64(at).is_ok_and(|v| v == 0.5)
                && r.pf64(at + 8).is_ok_and(|v| v == 0.5)
                && r.zeros(at + 16, end - at - 16)
                && objat(r, end)
        })
}

/// `moTempAxisRef_w` (`tempaxis`).
pub(crate) fn tempaxis(r: &mut Reader<'_>) -> Res<V> {
    let e = r.ptr(None)?;
    if let Some(start) = mate_selection_start(r, r.p).filter(|_| r.st.mate) {
        // In a mate, the axis is a selection after its entry.
        r.p = start + 2;
        return super::ctx::mateselection(r, "moTempAxisRef_w", e);
    }
    if r.st.mate && r.zeros(r.p, 2) && objat(r, r.p + 2) {
        // In a mate's selection list: u16 `0` before the next selection.
        r.skip(2);
        return Ok(V::from(e));
    }
    if r.eq(r.p, &[1, 0, 0, 0, 0, 0, 0, 0]) && r.eq(r.p + TEMP_AXIS_RUN_AT, &m3()) {
        // A component axis: u32 `1`, u32 `0`, four u32, the -12345 run, u32
        // `0`, the version slot and zero bytes before the axis.
        r.skip(TEMP_AXIS_RUN_AT + m3().len());
        r.expect_zeros(4, "temp axis u32 0 after the run")?;
        r.u32()?;
        if r.zeros(r.p, 12) && r.ffs(r.p + 12, 4) {
            // Twelve zero bytes, i32 `-1` and eight zero bytes.
            tempaxis_tail(r, "temp axis component -1")?;
        } else {
            r.expect_zeros(TEMP_AXIS_COMPONENT_ZEROS, "temp axis component zero bytes")?;
        }
        let z = if ver_or(r, 99999) < 15000 { 7 } else { 59 };
        if !r.eq(r.p + 8 * 7 + z, &FFFEFF) {
            // No name after the axis: the owner reads the axis.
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
        if is_handle_block_version(r, r.p)
            && !isver(r, r.p)
            && r.zeros(r.p + 4, TEMP_AXIS_COMPONENT_ZEROS)
        {
            // A handle-block version below the version numbers that the context component reads.
            r.skip(4);
        }
        tempaxis_tail(r, "temp axis -1")?;
    } else {
        r.expect_zeros(4, "temp axis u32 0")?;
        r.u32()?;
        if r.zeros(r.p, 4) && r.zeros(r.p + 8, 4) && r.eq(r.p + 12, &m3()) {
            // An identifier in the middle of the twelve zero bytes.
            r.skip(4);
            r.u32()?;
            r.skip(4);
        } else {
            r.expect_zeros(12, "temp axis zero bytes")?;
        }
        let pair_end = r.p + TEMP_AXIS_PAIR_LEN + 8;
        let address_zeros = if before_handle_gap(r) {
            TEMP_AXIS_ADDRESS_ZEROS_BEFORE_9000
        } else if r.ver == Some(TEMP_AXIS_LONG_ZEROS_VERSION)
            && r.zeros(pair_end, TEMP_AXIS_COMPONENT_ZEROS)
            && temp_axis_values_at(r, pair_end + TEMP_AXIS_COMPONENT_ZEROS)
        {
            // The axis values stand after twenty zero bytes, as in a component's axis.
            TEMP_AXIS_COMPONENT_ZEROS
        } else {
            TEMP_AXIS_ADDRESS_ZEROS
        };
        if r.eq(r.p, &M12345[..TEMP_AXIS_PAIR_LEN])
            && r.zeros(r.p + TEMP_AXIS_PAIR_LEN, 4)
            && r.zeros(pair_end, address_zeros)
        {
            // Two handle words, a zero u32, a stream address and zero bytes
            // stand where the three-word form has its block.
            r.skip(TEMP_AXIS_PAIR_LEN + 4);
            r.u32()?;
            r.expect_zeros(address_zeros, "temp axis address zero")?;
        } else {
            if r.eq(r.p, &m3()) || (r.zeros(r.p + 12, 4) && isver(r, r.p + 16)) {
                r.skip(12);
            } else {
                r.expect_bytes(&m3()[..8], "temp axis -12345")?;
            }
            r.expect_zeros(4, "")?;
            if isver(r, r.p) || (r.zeros(r.p + 4, 12) && r.ffs(r.p + 16, 4)) {
                // The version word, or four bytes before twelve zero bytes and four `ff` bytes.
                r.skip(4);
            }
            tempaxis_tail(r, "temp axis -1 b")?;
        }
    }
    let z = if ver_or(r, 99999) < 15000 { 7 } else { 59 };
    let values_end = r.p + 8 * 7;
    if !r.eq(values_end + z, &FFFEFF) {
        if temp_axis_halves_at(r, values_end).is_some() {
            // No name: zero bytes with two f64 `0.5` among them, then the next object.
            let ax = f64s(r, 7)?;
            r.p = values_end + TEMP_AXIS_HALVES_BLOCK;
            return Ok(V::List(vec![V::from(e), ax]));
        }
        if let Some(run) = (0..=TEMP_AXIS_UNNAMED_ZEROS)
            .find(|&run| r.zeros(values_end, run) && objat(r, values_end + run))
        {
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

/// `moExtensionLineIndicator_c` (`extline`).
pub(crate) fn extline(r: &mut Reader<'_>) -> Res<V> {
    let p = r.ptr(None)?;
    let w = r.u16()?;
    Ok(V::List(vec![V::from(p), V::from(w)]))
}

/// `moOneContour_c` (`onecontour`).
pub(crate) fn onecontour(r: &mut Reader<'_>) -> Res<V> {
    let n = u32::from(r.u16()?);
    let mut out = r.object_list_storage(n)?;
    for item in &mut out {
        *item = V::from(r.ptr(None)?);
    }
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

/// The most sketch chains a chooser writes without their array.
const CHOOSER_CHAINS: u16 = 64;
/// The bytes of the u32 and u16 pair after those chains.
const CHOOSER_PAIR: usize = 6;
/// How far after a chooser's chains their pair can start.
const CHOOSER_CHAIN_REACH: usize = 1024;

/// Whether a contour group block starts at `at`: u32 `100000` + *g*, u16
/// *g* and a `moOneContour_c`.
fn contour_groups_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(word) = r.pu32(at) else {
        return false;
    };
    (word == GROUP_ID_BASE && r.zeros(at + 4, 2))
        || (word > GROUP_ID_BASE
            && word <= GROUP_ID_BASE + CONTOUR_GROUP_LIMIT
            && r.pu16(at + 4)
                .is_ok_and(|g| u32::from(g) == word - GROUP_ID_BASE)
            && isclass(r, at + 6, &["moOneContour_c"]).unwrap_or(false))
}

/// The most contour groups a group block holds.
const CONTOUR_GROUP_LIMIT: u32 = 4096;

/// Two hop lists (u16 count and pointers, twice); returns their lengths.
/// The largest u32 that can stand in place of a chooser's two hop lists.
const CHOOSER_WORD_MAX: u32 = 64;
/// How far a handle block's i32 `-12345` run can stand after that u32.
const CHOOSER_WORD_HANDLE_REACH: usize = 40;

/// Whether a small u32 and the next object stand at the reader's position, in place of a
/// chooser's two hop lists.
fn chooser_word_one_at(r: &Reader<'_>) -> bool {
    r.pu32(r.p)
        .is_ok_and(|w| (1..=CHOOSER_WORD_MAX).contains(&w))
        && objat(r, r.p + 4)
}

/// Whether a small u32 (at least `2`) stands at the reader's position in place of a chooser's two
/// hop lists, with a handle block's i32 `-12345` run after it and no object between them.
fn chooser_word_before_handle_block_at(r: &Reader<'_>) -> bool {
    let start = r.p + 4;
    r.pu32(r.p)
        .is_ok_and(|w| (2..=CHOOSER_WORD_MAX).contains(&w))
        && r.find(&M12345, start, start + CHOOSER_WORD_HANDLE_REACH)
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

/// One hop of a chooser's hop list, which its group identifier can
/// precede.
fn hop(r: &mut Reader<'_>) -> Res<()> {
    if !objat(r, r.p)
        && (GROUP_ID_BASE..GROUP_ID_BASE + 4096).contains(&r.pu32(r.p)?)
        && objat(r, r.p + 4)
    {
        r.skip(4);
    }
    r.ptr(None)?;
    Ok(())
}

fn triple(bid: u32, n: u16, m: u16) -> V {
    V::List(vec![V::from(bid), V::from(n), V::from(m)])
}

/// The first group identifier (`100000` + *G*).
const GROUP_ID_BASE: u32 = 100_000;

/// A chooser box with no chains: a little-endian u16 and one handle object or a null pointer
/// before its group identifier.
fn chooser_handle(r: &mut Reader<'_>) -> Res<()> {
    let wide_handle = r.p + CHOOSER_PAIR;
    if r.pu32(r.p)? <= u32::from(CHOOSER_CHAINS)
        && r.pu16(r.p + 4)? <= CONTOUR_HOP_LIMIT
        && known_handle_at(r, wide_handle)
        && contour_groups_at(r, wide_handle + HANDLE_OBJECT_BYTES)
    {
        // A u32 and a u16 before the handle and the contour group block.
        r.skip(CHOOSER_PAIR);
        r.ptr(None)?;
        return Ok(());
    }
    let handle_at = r.p + 2;
    if r.pu16(r.p)? <= CONTOUR_HOP_LIMIT
        && r.zeros(handle_at, 2)
        && (GROUP_ID_BASE..GROUP_ID_BASE + 4096).contains(&r.pu32(handle_at + 2)?)
    {
        // The u16 and a null handle before the group identifier.
        r.skip(4);
        return Ok(());
    }
    let group_at = handle_at + HANDLE_OBJECT_BYTES;
    if r.pu16(r.p)? <= CONTOUR_HOP_LIMIT
        && known_handle_at(r, handle_at)
        && (GROUP_ID_BASE..GROUP_ID_BASE + 4096).contains(&r.pu32(group_at)?)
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
    if r.zeros(r.p + 4, 8) && objat(r, r.p + 12) {
        r.skip(8);
    } else if (r.zeros(r.p + 4, 4) && objat(r, r.p + 8))
        || r.eq(r.p + 4, &[0, 0, 1, 0, 0, 0])
        || (r
            .pu16(r.p + 4)
            .is_ok_and(|n| (1..=CONTOUR_HOP_LIMIT).contains(&n))
            && objat(r, r.p + 6))
    {
        r.skip(4);
    }
}

/// A known handle class tag at `at`.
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
        if r.p + lead + 2 <= r.len()
            && (GROUP_ID_BASE..GROUP_ID_BASE + 4096).contains(&r.pu32(r.p + lead - 4)?)
            && hops_at(r, r.p + lead)?
        {
            r.skip(lead);
            return Ok(());
        }
    }
    Ok(())
}

/// Whether a hop list (a u16 count and, when it is not `0`, an object or a
/// reference) starts at `at`.
fn hops_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if at + 4 > r.len() {
        return Ok(false);
    }
    let n = r.pu16(at)?;
    Ok(n <= CONTOUR_HOP_LIMIT && (n == 0 || objat(r, at + 2)))
}

/// Bytes of a handle object: its class tag, u16 slot, i32 and u32.
const HANDLE_OBJECT_BYTES: usize = 12;

/// The most hops in a contour chooser's hop list.
const CONTOUR_HOP_LIMIT: u16 = 64;

/// `contourchooser`'s several-contours form, read with `SKBOX` set.
fn contours_boxed(r: &mut Reader<'_>, g: u16, cs: &mut usize) -> Res<V> {
    for i in 0..g {
        if i != 0 {
            r.ptr(Some(&["moOneContour_c"]))?;
            *cs += 1;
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
        while isclass(r, r.p, &["suObArray"])?
            || (r.zeros(r.p, 2) && isclass(r, r.p + 2, &["suObArray"])?)
        {
            // A further array of chains, after an optional u16 `0`.
            if !objat(r, r.p) {
                r.skip(2);
            }
            r.ptr(Some(&["suObArray"]))?;
        }
        if r.pu16(r.p + 2)? == 0
            && (1..=CONTOUR_HOP_LIMIT).contains(&r.pu16(r.p + 4)?)
            && objat(r, r.p + 6)
            && !objat(r, r.p + 2)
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
    let bare = (1..=CHOOSER_CHAINS).contains(&chains) && isclass(r, r.p + 2, &["moSketchChain_c"])?;
    let pair_at = (r.p..r.p + CHOOSER_CHAIN_REACH).find(|&q| {
        let handle = q + CHOOSER_PAIR;
        r.pu32(q)
            .is_ok_and(|word| word <= u32::from(CHOOSER_CHAINS))
            && r.pu16(q + 4).is_ok_and(|w| Ok(u32::from(w)) == r.pu32(q))
            && r.tagged_class_at(handle)
                .is_some_and(|c| c.ends_with("Handle"))
            && contour_groups_at(r, handle + HANDLE_OBJECT_BYTES)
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
        .find(|&lead| contour_groups_at(r, r.p + lead))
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

/// `contourchooser`'s boxes, read with `SKBOX` set.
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
            while isclass(r, r.p, &["suObArray"])?
                || (r.zeros(r.p, 2) && isclass(r, r.p + 2, &["suObArray"])?)
            {
                // A further array of chains, after an optional u16 `0`.
                if !objat(r, r.p) {
                    r.skip(2);
                }
                r.ptr(Some(&["suObArray"]))?;
            }
            chooser_handle(r)?;
        } else {
            r.u16()?;
            r.u16()?;
            chooser_handle(r)?;
        }
        if let Some(z) = CONTOUR_GROUP_LEADS
            .into_iter()
            .find(|&z| r.zeros(r.p, z) && contour_groups_at(r, r.p + z))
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

/// The zero bytes that can stand before a contour chooser's group block.
const CONTOUR_GROUP_LEADS: [usize; 3] = [0, 4, 8];

/// The bytes of a contour chooser's word head before its `suObArray`: u32 `0`,
/// two u32 and a u16.
const CHOOSER_WORD_HEAD: usize = 14;

/// `moContourChooser_c` (`contourchooser`).
pub(crate) fn contourchooser(r: &mut Reader<'_>) -> Res<V> {
    let g = r.u16()?;
    if g == 0 && r.eq(r.p, &[1, 0, 0, 0]) && isclass(r, r.p + 16, &["suObArray"])? {
        r.skip(4);
        let bid = super::feature::short_or_long_ref(r)?;
        r.u32()?;
        r.u32()?;
        r.u16()?;
        r.ptr(Some(&["suObArray"]))?;
        while isclass(r, r.p, &["suObArray"])?
            || (r.zeros(r.p, 2) && isclass(r, r.p + 2, &["suObArray"])?)
        {
            // A further array of chains, after an optional u16 `0`.
            if !objat(r, r.p) {
                r.skip(2);
            }
            r.ptr(Some(&["suObArray"]))?;
        }
        if r.pu16(r.p + 2)? == 0
            && (1..=CONTOUR_HOP_LIMIT).contains(&r.pu16(r.p + 4)?)
            && objat(r, r.p + 6)
            && !objat(r, r.p + 2)
        {
            r.skip(4);
        }
        chooser_handle(r)?;
        skip_chooser_group_id(r)?;
        skip_chooser_tail_word(r);
        let (n, m) = hops2(r)?;
        return Ok(V::List(vec![V::Int(0), V::List(vec![triple(bid, n, m)])]));
    }
    if g == 0 && r.zeros(r.p, 4) && isclass(r, r.p + CHOOSER_WORD_HEAD, &["suObArray"])? {
        r.skip(4);
        let count = r.u32()?;
        let bid = r.u32()?;
        r.u16()?;
        r.ptr(Some(&["suObArray"]))?;
        while isclass(r, r.p, &["suObArray"])? {
            // A further array of chains.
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
    if g > 1 && isclass(r, r.p + 2, &["moBBoxCenterData_c"])? {
        r.st.core.skbox = true;
        let res = contours_boxed(r, g, &mut cs);
        r.st.core.skbox = false;
        return res;
    }
    for _ in 1..g {
        r.ptr(None)?;
        cs += 1;
    }
    r.st.core.skbox = true;
    let res = contour_boxes(r, g, cs);
    r.st.core.skbox = false;
    res
}

/// The bytes of a slot's record block before its six handles.
const SLOT_BLOCKS: [usize; 2] = [72, 64];

/// `sgSlot_c` (`slot`).
pub(crate) fn slot(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    let sid = r.u32()?;
    let blk = r.p;
    let len = SLOT_BLOCKS
        .into_iter()
        .find(|&len| r.pu16(blk + len).is_ok_and(|w| known_tag(r, w)))
        .unwrap_or(SLOT_BLOCKS[0]);
    r.skip(len);
    let mut hs = Vec::new();
    for _ in 0..6 {
        hs.push(V::from(r.ptr(None)?));
    }
    // The little-endian u32 at byte 17 of the 72-byte block.
    let kind = r.pu32(blk + 17)?;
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
    let sel = r.u16()?;
    let index = if sel == 0x7fff {
        // The long form: a u32 class index with its top bit set.
        let long = r.u32()?;
        (long & 0x8000_0000 != 0).then_some(long & 0x7fff_ffff)
    } else {
        (sel & 0x8000 != 0 && sel != 0xffff).then_some(u32::from(sel & 0x7fff))
    };
    let nested = index
        .and_then(|index| r.known.get(&index).cloned())
        .filter(|class| &**class == "sgSlotHandle");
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

/// How far after a composite profile's version its value block can start.
const COMP_PROFILE_VALUE_REACH: usize = 64;
/// The words before a composite profile's box in place of its `ff` run.
const COMP_PROFILE_BOX_HEAD: [u8; 11] = [0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0];
/// The largest of the four u32 after that block's f64.
const COMP_PROFILE_WORD_MAX: u32 = 255;

/// How far the next object can stand after a component profile's identifier.
const COMP_PROFILE_ID_VALUES_REACH: usize = 128;

/// Where the next object stands when a component profile's handle block ends at `at` with twelve
/// zero bytes, i32 `-1` and a u32 identifier: right after the identifier, or after values that
/// open with a normal f64 (not a denormal, as words such as i32 `-7` and u32 `0` read) and hold
/// no object.
fn comp_profile_id_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let id = at + COMP_PROFILE_ID_LEAD + 4;
    if !r.zeros(at, COMP_PROFILE_ID_LEAD) || !r.ffs(at + COMP_PROFILE_ID_LEAD, 4) || objat(r, id) {
        return None;
    }
    let values = id + 4;
    if objat(r, values) {
        return Some(values);
    }
    r.pf64(values)
        .is_ok_and(f64::is_normal)
        .then(|| (values + 8..values + COMP_PROFILE_ID_VALUES_REACH).find(|&q| objat(r, q)))
        .flatten()
}

/// The zero runs that can stand before an owner block's fixed bytes after a profile.
const OWNER_HEAD_ZEROS: [usize; 8] = [0, 2, 4, 8, 10, 12, 14, 16];
/// The fixed bytes of a feature block before its tail record.
const OWNER_BLOCK_FIXED: usize = 35;

/// Whether an owner feature's block head stands at `at`: u32 `1` and four zero bytes, or zero
/// bytes, and then the block's fixed bytes and its tail record.
fn owner_head_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if r.eq(at, &[1, 0, 0, 0]) && r.zeros(at + 4, 4) {
        return Ok(true);
    }
    for z in OWNER_HEAD_ZEROS {
        if r.zeros(at, z) && super::feature::tailat(r, at + z + OWNER_BLOCK_FIXED)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `moCompProfile_c`, `moCompReferenceCurve_c` (`compprofile`).
/// The zero bytes that open a component profile's identifier block, and that end it.
const COMP_PROFILE_ID_LEAD: usize = 12;
/// The bytes of that block before its closing zero bytes.
const COMP_PROFILE_ID_TAIL: usize = 32;
/// Offset of the eight `ff` bytes after a component profile value block:
/// twelve zero bytes, i32 `-1`, an f64 and nine zero bytes.
const COMP_PROFILE_VALUED_TAIL: usize = 33;
/// How far a component curve in a mate looks for its `ff` and zero run.
const COMP_PROFILE_TAIL_GAP: usize = 64;
/// How far a component profile's handle block can follow its feature number.
const COMP_PROFILE_HANDLE_REACH: usize = 40;

/// The words after a comp profile's chooser count: -1 and u32 `0`.
const COMP_PROFILE_CHOOSER_HEAD: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
/// The largest chooser count a comp profile writes before its contour chooser.
const COMP_PROFILE_CHOOSER_LIMIT: u32 = 64;
/// How far after a comp profile's contour chooser its -12345 run starts.
const COMP_PROFILE_CHOOSER_REACH: usize = 96;

/// Where a profile's f64 value stands when zero and `ff` bytes, the value, four small u32 and f64
/// `1` reach the next object.
fn valued_profile_end(r: &Reader<'_>) -> Option<usize> {
    (r.p..r.p + COMP_PROFILE_VALUE_REACH).find(|&q| {
        r.slice(r.p, q - r.p)
            .iter()
            .all(|&byte| byte == 0 || byte == 0xff)
            && (0..4).all(|i| {
                r.pu32(q + 8 + 4 * i)
                    .is_ok_and(|w| w <= COMP_PROFILE_WORD_MAX)
            })
            && !r.zeros(q + 8, 16)
            && r.pf64(q + 24).is_ok_and(|v| v == 1.0)
            && objat(r, q + 32)
    })
}

/// The bytes before a profile point form's point: eight zero bytes, or twelve zero bytes and
/// i32 `-1`.
fn point_profile_lead(r: &Reader<'_>) -> usize {
    if r.zeros(r.p, 12) && r.ffs(r.p + 12, 4) {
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
    let point_at = r.p + lead;
    if !(r.zeros(r.p, lead.min(12))
        && (0..3).all(|i| r.pf64(point_at + 8 * i).is_ok_and(f64::is_finite))
        && !r.zeros(point_at, POINT_BYTES))
    {
        return None;
    }
    let words_at = point_at + POINT_BYTES + COMP_PROFILE_POINT_GAP;
    (words_at + 8..words_at + COMP_PROFILE_VALUE_REACH)
        .find(|&q| {
            r.zeros(words_at + 8, q - 8 - words_at)
                && r.pf64(q).is_ok_and(|v| v == 1.0)
                && objat(r, q + 8)
        })
        .map(|q| q + 8)
}

/// The offset of the ten values of a profile's valued handle form from its version's end.
const VALUED_HANDLE_VALUES_AT: usize = 22;
/// The values of that form.
const VALUED_HANDLE_VALUES: usize = 10;

/// Where a profile's valued handle form ends when it stands at `at`, after its handle block
/// version: eight zero bytes, a u32, u32 `1`, i32 `-1`, u16 `0`, ten f64, u32 `0` and a tail (none,
/// a u16, a u32 or two u32) before the next object.
fn valued_handle_profile_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let values_end = at + VALUED_HANDLE_VALUES_AT + 8 * VALUED_HANDLE_VALUES;
    (r.zeros(at, COMP_PROFILE_POINT_LEAD)
        && r.eq(at + 12, &[1, 0, 0, 0])
        && r.ffs(at + 16, 4)
        && r.zeros(at + 20, 2)
        && (0..VALUED_HANDLE_VALUES).all(|i| {
            r.pf64(at + VALUED_HANDLE_VALUES_AT + 8 * i)
                .is_ok_and(f64::is_finite)
        })
        && r.zeros(values_end, 4))
    .then(|| {
        [0, 2, 4, 8]
            .into_iter()
            .map(|n| values_end + 4 + n)
            .find(|&end| objat(r, end))
    })
    .flatten()
}

/// Reads a profile's point form that ends at `end`: its point and two u32.
fn point_profile(r: &mut Reader<'_>, end: usize) -> Res<(V, V)> {
    r.p += point_profile_lead(r);
    let point = f64s(r, 3)?;
    r.skip(COMP_PROFILE_POINT_GAP);
    let words = V::List(vec![V::from(r.u32()?), V::from(r.u32()?)]);
    r.p = end;
    Ok((point, words))
}

pub(crate) fn compprofile(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    // A component named inline can still write its feature number, time
    // stamp and handle block.
    if r.st.mate
        && component
            .value()
            .is_some_and(|value| value.get("instance").as_str().is_some())
        && r.find(&M12345[..8], r.p + 8, r.p + COMP_PROFILE_HANDLE_REACH)
            .is_none()
    {
        return Ok(V::map([("component", V::from(component))]));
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
    let Some(j) = r.find(&M12345[..8], r.p, r.p + 40) else {
        return Err(bad("comp profile -12345"));
    };
    r.p = j;
    while r.eq(r.p, &[0xc7, 0xcf, 0xff, 0xff]) {
        r.p += 4;
    }
    r.expect_zeros(4, "comp profile u32 0")?;
    r.u32()?;
    let handle_point = r.p + COMP_PROFILE_HANDLE_POINT;
    if r.zeros(r.p, 12)
        && r.ffs(r.p + 12, 4)
        && r.zeros(r.p + 20, 2)
        && (0..3).all(|i| r.pf64(handle_point + 8 * i).is_ok_and(f64::is_finite))
    {
        let after = handle_point + POINT_BYTES;
        if let Some(z) =
            (0..=COMP_PROFILE_VALUE_REACH).find(|&z| r.zeros(after, z) && objat(r, after + z))
        {
            // Twelve zero bytes, i32 `-1`, a u32, u16 `0`, the point and zero
            // bytes up to the next object.
            r.skip(16);
            let id = r.u32()?;
            r.skip(2);
            let point = f64s(r, 3)?;
            r.skip(z);
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("id", V::from(id)),
                ("point", point),
            ]));
        }
    }
    if let Some(end) = point_profile_end(r) {
        let (point, words) = point_profile(r, end)?;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("point", point),
            ("words", words),
        ]));
    }
    if r.zeros(r.p, COMP_PROFILE_POINT_LEAD)
        && !r.zeros(r.p + COMP_PROFILE_POINT_LEAD, 4)
        && objat(r, r.p + COMP_PROFILE_POINT_LEAD + 4)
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
        let tail = r.slice(r.p, end - r.p).to_vec();
        r.p = end;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("id", V::from(id)),
            ("values", values),
            ("tail", V::Bytes(tail)),
        ]));
    }
    if r.zeros(r.p, COMP_PROFILE_ID_LEAD)
        && r.ffs(r.p + COMP_PROFILE_ID_LEAD, 4)
        && r.zeros(r.p + COMP_PROFILE_ID_LEAD + 12, 4)
        && r.zeros(r.p + COMP_PROFILE_ID_TAIL, COMP_PROFILE_ID_LEAD)
        && (super::feature::word_lead_at(r, r.p + COMP_PROFILE_ID_TAIL + COMP_PROFILE_ID_LEAD)
            || super::feature::objat(r, r.p + COMP_PROFILE_ID_TAIL + COMP_PROFILE_ID_LEAD)
            || owner_head_at(r, r.p + COMP_PROFILE_ID_TAIL + COMP_PROFILE_ID_LEAD)?)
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
    if let Some((point_at, words, end)) = comp_profile_point_end(r) {
        // Zero bytes, three or four f64 (a point and a value), u32 `1`, a u32, zero bytes and
        // f64 `1` before the next object.
        r.p = point_at;
        let point = f64s(r, (words - point_at) / 8)?;
        r.p = words + 4;
        let word = r.u32()?;
        r.p = end;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("point", point),
            ("word", V::from(word)),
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
    let marked = r
        .find(&1.0_f64.to_le_bytes(), r.p, r.p + 40)
        .filter(|&at| {
            r.slice(r.p, at - r.p)
                .iter()
                .all(|&byte| byte == 0 || byte == 0xff)
                && r.byte(at + 8).is_ok_and(|flag| flag <= 1)
        })
        .or_else(|| {
            // A u32 `1` can stand in the run before the f64 `1`.
            r.find(&1.0_f64.to_le_bytes(), r.p, r.p + COMP_PROFILE_VALUE_REACH)
                .filter(|&at| {
                    r.slice(r.p, at - r.p)
                        .iter()
                        .all(|&byte| matches!(byte, 0 | 1 | 0xff))
                        && r.byte(at + 8).is_ok_and(|flag| flag <= 1)
                })
        })
        .or_else(|| {
            // Zero bytes, an f64 and u32 `1`, then zero bytes up to the f64
            // `1`.
            let at = r.find(&1.0_f64.to_le_bytes(), r.p, r.p + COMP_PROFILE_VALUE_REACH)?;
            (r.p..at.checked_sub(12)?)
                .find(|&q| {
                    r.zeros(r.p, q - r.p)
                        && r.eq(q + 8, &[1, 0, 0, 0])
                        && r.zeros(q + 12, at - q - 12)
                })
                .filter(|_| r.byte(at + 8).is_ok_and(|flag| flag <= 1))
                .map(|_| at)
        });
    if marked.is_none() {
        if let Some(at) = valued_profile_end(r) {
            // An f64, four small u32 and f64 `1` before the next object.
            let value = r.pf64(at)?;
            r.p = at + 32;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("faceted", V::from(faceted)),
                ("value", V::from(value)),
            ]));
        }
    }
    let Some(marker) = marked else {
        let Some(tail_at) = r.find(&tail, r.p, r.p + COMP_PROFILE_TAIL_GAP) else {
            return Err(bad(format!("comp profile f64 1 at +{}", r.p)));
        };
        let valued = tail_at == r.p + COMP_PROFILE_VALUED_TAIL
            && r.zeros(r.p, 12)
            && r.ffs(r.p + 12, 4)
            && r.zeros(r.p + 24, COMP_PROFILE_VALUED_TAIL - 24);
        if !valued
            && r.slice(r.p, tail_at - r.p)
                .iter()
                .any(|&byte| !matches!(byte, 0 | 0x40 | 0xff))
        {
            return Err(bad(format!("comp profile f64 1 at +{}", r.p)));
        }
        let value = if valued {
            V::from(r.pf64(r.p + 16)?)
        } else {
            V::None
        };
        r.p = tail_at + tail.len();
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("faceted", V::from(faceted)),
            ("value", value),
        ]));
    };
    let mut fl = r.byte(marker + 8)?;
    r.p = marker + 9;
    let mut chooser = Ptr::Null;
    if fl == 0
        && r.pu32(r.p)
            .is_ok_and(|n| (1..=COMP_PROFILE_CHOOSER_LIMIT).contains(&n))
        && r.eq(r.p + 4, &COMP_PROFILE_CHOOSER_HEAD)
        && objat(r, r.p + 4 + COMP_PROFILE_CHOOSER_HEAD.len())
    {
        r.skip(4 + COMP_PROFILE_CHOOSER_HEAD.len());
        chooser = r.ptr(Some(&["moContourChooser_c"]))?;
        let Some(j) = r.find(&M12345[..8], r.p, r.p + COMP_PROFILE_CHOOSER_REACH) else {
            if let Some(next) = (r.p..r.p + COMP_PROFILE_CHOOSER_REACH)
                .find(|&q| objat(r, q))
                .filter(|&q| r.slice(r.p, q - r.p).iter().all(|&b| b <= 2))
            {
                // A small word and zero bytes up to the next object, with no handle block.
                r.p = next;
                return Ok(V::map([
                    ("fid", V::from(fid)),
                    ("chooser", V::from(chooser)),
                ]));
            }
            return Err(bad("comp profile -12345 after the contour chooser"));
        };
        r.p = j;
        while r.eq(r.p, &[0xc7, 0xcf, 0xff, 0xff]) {
            r.p += 4;
        }
        r.expect_zeros(4, "comp profile u32 0")?;
        r.u32()?;
        if let Some(at) = valued_profile_end(r) {
            // An f64, four small u32 and f64 `1` before the next object.
            let value = r.pf64(at)?;
            r.p = at + 32;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("chooser", V::from(chooser)),
                ("value", V::from(value)),
            ]));
        }
        if let Some(end) = point_profile_end(r) {
            let (point, words) = point_profile(r, end)?;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("chooser", V::from(chooser)),
                ("point", point),
                ("words", words),
            ]));
        }
        if let Some((point_at, words, end)) = comp_profile_point_end(r) {
            // Zero bytes, three or four f64, u32 `1`, a u32, zero bytes and f64 `1`.
            r.p = point_at;
            let point = f64s(r, (words - point_at) / 8)?;
            r.p = words + 4;
            let word = r.u32()?;
            r.p = end;
            return Ok(V::map([
                ("fid", V::from(fid)),
                ("chooser", V::from(chooser)),
                ("point", point),
                ("word", V::from(word)),
            ]));
        }
        let Some(at) = r.find(&1.0_f64.to_le_bytes(), r.p, r.p + 40) else {
            return Err(bad(format!(
                "comp profile f64 1 after the contour chooser at +{}",
                r.p
            )));
        };
        fl = r.byte(at + 8)?;
        r.p = at + 9;
    }
    let body = if fl != 0 && r.eq(r.p, &[1]) && r.ffs(r.p + 1, 8) {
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
            .find(|&z| r.zeros(r.p, z) && (objat(r, r.p + z) || r.ffs(r.p + z, 8)))
        else {
            return Err(bad("comp profile box tail"));
        };
        r.skip(z);
    } else {
        r.expect_bytes(&x, "comp profile ff")?;
        let head = &COMP_PROFILE_BOX_HEAD[1..];
        let values_at = r.p + head.len() + 32;
        let lead = (0..=COMP_PROFILE_LOFT_ZEROS).find(|&z| {
            r.zeros(values_at, z)
                && (0..COMP_PROFILE_LOFT_VALUES).all(|i| {
                    r.pf64(values_at + z + 8 * i)
                        .is_ok_and(|v| v.is_finite() && v != 0.0)
                })
        });
        let head_at = r.pu32(r.p).is_ok_and(|w| w <= 1) && r.eq(r.p + 4, &head[4..]);
        if let (true, Some(z)) = (body == 0 && chooser.is_obj() && head_at, lead) {
            // After the `ff` block: the box head (u32 `0` or `1`, i32 `-1`, u16 `0`), the box,
            // zero bytes and five f64.
            r.skip(head.len());
            f64s(r, 4)?;
            r.skip(z);
            f64s(r, COMP_PROFILE_LOFT_VALUES)?;
            if let Some(next) = (r.p..r.p + COMP_PROFILE_LOFT_TAIL_REACH).find(|&q| {
                objat(r, q)
                    && r.pu16(q - 2)
                        .is_ok_and(|n| (1..=COMP_PROFILE_LOFT_CONTACTS).contains(&n))
                    && isclass(r, q, &["moWireContact_c"]).unwrap_or(false)
            }) {
                // Words up to the loft's contact count.
                r.p = next - 2;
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

/// How far a loft profile's words run after its values.
const COMP_PROFILE_LOFT_TAIL_REACH: usize = 512;
/// The most zero bytes between a loft profile's box and its values.
const COMP_PROFILE_LOFT_ZEROS: usize = 128;
/// The f64 values after a loft profile's box.
const COMP_PROFILE_LOFT_VALUES: usize = 5;
/// The most contacts a loft's contact count gives.
const COMP_PROFILE_LOFT_CONTACTS: u16 = 64;

/// The words after a wire contact's first point: u32 `0`, u32 `1` and i32
/// `-1`.
const WIRE_CONTACT_HEAD: [u8; 12] = [0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];

/// The largest of the two words a wire contact can write after u32 `0` and u32 `1`.
const WIRE_CONTACT_WORD_MAX: u32 = 2;

/// The most contacts of a wire contact list.
const WIRE_CONTACTS: u16 = 4096;

/// `moWireContact_c` (`wirecontact`): three f64 and the words after them, or
/// a contact list.
pub(crate) fn wirecontact(r: &mut Reader<'_>) -> Res<V> {
    if r.pu16(r.p).is_ok_and(|n| (1..=WIRE_CONTACTS).contains(&n)) && objat(r, r.p + 2) {
        // A little-endian u16 count and that many `moContactData_c`.
        let n = r.u16()?;
        let mut contacts = Vec::new();
        for _ in 0..n {
            contacts.push(V::from(r.ptr(None)?));
        }
        return Ok(V::List(contacts));
    }
    let a = f64s(r, 3)?;
    let bare = WIRE_CONTACT_HEAD.len() + 4;
    if r.eq(r.p, &WIRE_CONTACT_HEAD)
        && r.pu32(r.p + WIRE_CONTACT_HEAD.len()).is_ok_and(|w| w <= 1)
        && objat(r, r.p + bare)
    {
        // A u32 flag (`0` or `1`) in place of u16 `2` and the second point.
        r.skip(WIRE_CONTACT_HEAD.len());
        let flag = r.u32()?;
        return Ok(V::List(vec![a, V::from(flag)]));
    }
    if r.eq(r.p, &WIRE_CONTACT_HEAD[..8])
        && (0..2).all(|i| {
            r.pu32(r.p + 8 + 4 * i)
                .is_ok_and(|w| w <= WIRE_CONTACT_WORD_MAX)
        })
        && objat(r, r.p + 16)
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
    if (!r.zeros(r.p, 4) || (r.zeros(r.p + 8, 6) && r.ffs(r.p + 14, 8)))
        && r.pf64(r.p).is_ok_and(|v| v.is_finite() && v != 0.0)
        && r.zeros(r.p + 8, 4)
    {
        // A surface operand's second parameter.
        let s = r.f64()?;
        r.skip(4);
        return Ok(V::List(vec![V::from(t), V::from(s)]));
    }
    r.expect_zeros(4, "dim entity help u32 0")?;
    Ok(V::from(t))
}

/// `moDimText_c` (`dimtext`): records the text, its position and its
/// character format, written in place or earlier, in [`Reader::texts`].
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
    if reader.eq(reader.p, &[0xff, 0xfe, 0xff]) {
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

/// How [`text_path_body`] found a text path's compressed body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathBlock {
    /// After a line reference's geometry block.
    Line,
    /// At the first body header with no class tag before it.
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
    let line_form = [0, 4]
        .into_iter()
        .filter(|&gap| reader.zeros(after_path, gap))
        .map(|gap| after_path + gap + TEXT_PATH_LINE_BLOCK)
        .find(|&at| {
            reader.zeros(at - TEXT_PATH_LINE_ZEROS, TEXT_PATH_LINE_ZEROS)
                && body_header_at(reader, at).unwrap_or(false)
        });
    if let Some(at) = line_form {
        return Ok((at, PathBlock::Line));
    }
    for at in after_path..after_path + TEXT_PATH_BODY_REACH {
        if !body_header_at(reader, at).unwrap_or(false) {
            continue;
        }
        if super::feature::next_object_within(reader, after_path, at - after_path)?.is_some() {
            break;
        }
        return Ok((at, PathBlock::Searched));
    }
    Err(bad("text path: no body"))
}

/// The zero bytes that end a line reference's geometry block.
const TEXT_PATH_LINE_ZEROS: usize = 9;

/// The bytes of a line reference's geometry block: six f64 and
/// [`TEXT_PATH_LINE_ZEROS`] zero bytes.
const TEXT_PATH_LINE_BLOCK: usize = 6 * 8 + TEXT_PATH_LINE_ZEROS;

/// The most bytes from a text path's references to its compressed body.
const TEXT_PATH_BODY_REACH: usize = 512;

/// Whether a compressed body's header starts at `at`: byte `0`, a u32 size,
/// byte `0` and the size less five.
fn body_header_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if at + 10 > r.len() || r.byte(at)? != 0 || r.byte(at + 5)? != 0 {
        return Ok(false);
    }
    let size = r.pu32(at + 1)?;
    Ok(size > 5 && r.pu32(at + 6)? == size - 5)
}

/// The largest flag word before a character format's outlines.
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

/// The height slot of a character format sized in points.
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
        s += u64::from(count);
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
        p += u64::from(count);
    }
    let left = i128::try_from(r.len()).map_err(|_| bad("stream length exceeds i128"))?
        - i128::try_from(r.p).map_err(|_| bad("position exceeds i128"))?;
    if i128::from(p) * 24 > left {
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

/// The most entries a block's entity-handle table holds.
const ENTITY_HANDLE_OBJECTS: u32 = 64;

/// The zero bytes before an entity-handle table's chain counts.
const ENTITY_CHAIN_LEAD: usize = 16;

/// `sgEntHandleData_c` (`enthandledata`): a block's entity-handle table. u32 `0`, a u32, 22-byte entries (a
/// handle class token and 20 bytes of data) until a null token, sixteen zero bytes and two u32 with
/// that many sketch chains when they are non-zero, then a zero run, u32 `3` and either a
/// compressed body or u32 `1`, seven bytes and a u64. A table with entries takes as many further object
/// indices as its largest entry value plus one exceeds its entry count.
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
            .known
            .get(&u32::from(w & 0x7fff))
            .filter(|name| name.ends_with("Handle"))
            .cloned();
        let Some(handle) = handle.filter(|_| w & 0x8000 != 0) else {
            return Err(bad(format!("entity handle token {w:#x}")));
        };
        entries += 1;
        if entries > ENTITY_HANDLE_OBJECTS {
            return Err(bad("entity handle object count"));
        }
        // Each entry is a handle object; its component at +12 is a further
        // object when it is written with a class tag.
        r.objs.insert(r.counter, handle);
        r.bump_counter()?;
        let inner = r.pu16(r.p + 12)?;
        if inner & 0x8000 != 0 && inner != 0xffff {
            if let Some(class) = r.known.get(&u32::from(inner & 0x7fff)).cloned() {
                r.objs.insert(r.counter, class);
                r.bump_counter()?;
            }
        }
        r.skip(22);
    }
    if r.zeros(r.p, ENTITY_CHAIN_LEAD) && r.pu32(r.p + ENTITY_CHAIN_LEAD)? != 0 {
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
    let limit = (r.p + 80).min(r.len());
    let mut j = r.p;
    while j + 4 <= limit && !(r.eq(j, &[3, 0, 0, 0]) || r.eq(j, &[7, 0, 0, 0])) {
        j += 1;
    }
    if j + 4 > limit {
        return Err(bad(format!("entity handle tail 3 at +{}", r.p)));
    }
    if !r.zeros(r.p, j - r.p) {
        return Err(bad("entity handle tail zeros"));
    }
    r.p = j + 4;
    if r.byte(r.p)? == 0 {
        let a = r.pu32(r.p + 1)?;
        let b = r.pu32(r.p + 6)?;
        if i64::from(b) == i64::from(a) - 5 {
            blob(r)?;
            return Ok(());
        }
    }
    if r.u32()? != 1 {
        return Err(bad("entity handle tail 1"));
    }
    r.expect_zeros(7, "entity handle 7 zero")?;
    if r.zeros(r.p + 4, 2)
        && r.tagged_class_at(r.p + ENTITY_HANDLE_SHORT_TAIL)
            .is_some_and(|c| c.ends_with("Handle"))
    {
        // A u32 and u16 `0` in place of the u64, then the block's handle.
        r.skip(ENTITY_HANDLE_SHORT_TAIL);
    } else {
        r.u64()?;
    }
    Ok(())
}

/// The bytes of an entity-handle table's last value when a handle follows it after six bytes.
const ENTITY_HANDLE_SHORT_TAIL: usize = 6;

/// The bytes before a nested block instance's repeated identifier: the
/// identifier, a u32 and u16 `0`.
const NESTED_INSTANCE_HEAD: usize = 10;

/// Whether a nested block instance starts at `at`: an identifier, a u32,
/// u16 `0`, the identifier again and the instance marker.
fn nested_instance_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    Ok(r.pu32(at)? == r.pu32(at + NESTED_INSTANCE_HEAD)?
        && r.zeros(at + 8, 2)
        && isattr(r, at + NESTED_INSTANCE_HEAD + 4))
}

/// A sketch-block instance record from its marker to its last f64.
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

/// How far a block without a handle reaches to its plane.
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
        instances += 1;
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
        let Some(next) = (r.p..r.p + SG_BLOCK_NULL_REACH).find(|&q| objat(r, q)) else {
            return Err(bad(format!("sgBlock without handle at +{}", r.p)));
        };
        let words = r.slice(r.p, next - r.p).to_vec();
        r.p = next;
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
        // The tag of the class that an earlier block declared.
        let tag = r.pu16(r.p)?;
        let known = r.known.get(&u32::from(tag & 0x7fff));
        if tag & 0x8000 == 0 || known.is_none_or(|name| **name != *class) {
            return Err(bad("sgBlock handle data declaration"));
        }
        r.skip(2);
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

/// How far the squared length of an axis tail's direction can be from one.
const UNIT_DIRECTION_TOLERANCE: f64 = 1e-9;

/// Whether eight zero bytes, seven finite f64 whose last three are a unit
/// direction, and a zero byte follow at the read position.
fn axis_tail_follows(r: &Reader<'_>) -> bool {
    let values = r.p + 8;
    if !r.zeros(r.p, 8) || r.zeros(values, 8) || !matches!(r.byte(values + 56), Ok(0)) {
        return false;
    }
    let mut square = 0.0;
    for index in 0..7 {
        let Ok(value) = r.pf64(values + 8 * index) else {
            return false;
        };
        if !value.is_finite() {
            return false;
        }
        if index >= 4 {
            square += value * value;
        }
    }
    (square - 1.0).abs() <= UNIT_DIRECTION_TOLERANCE
}

/// The zero bytes after the version of a reference axis handle block with
/// two i32 `-12345`.
const AXIS_TWO_FORM_ZEROS: usize = 8;

/// The zero bytes after the box-form plane of an end specification's direction reference.
const END_DIRECTION_PLANE_TAIL: usize = 14;

/// The bytes of a reference curve's flag tail after its handle block: eight zero bytes, f64 `1`,
/// a flag byte and eight `ff` bytes.
const REF_CURVE_FLAG_TAIL: usize = 25;

/// The most bytes of a reference axis's or point's geometry.
const REF_AXIS_GEOMETRY_REACH: usize = 200;
/// The zero bytes between a reference curve's handle block version and its
/// f64 `1`.
const REF_CURVE_SCALE_LEAD: usize = 16;
/// The most zero bytes after that curve's two i32 `-1`.
const REF_CURVE_TAIL_ZEROS: usize = 16;
/// The most bytes of a reference curve's geometry.
const REF_CURVE_GEOMETRY_REACH: usize = 400;

/// Whether the object at `q` is a body entity (`moCompFace_c`, `moCompEdge_c`, `moCompVertex_c`)
/// followed by its component object, or another object.
fn entity_body_at(r: &Reader<'_>, q: usize) -> bool {
    let entity = r
        .tagged_class_at(q)
        .is_some_and(|c| matches!(&**c, "moCompFace_c" | "moCompEdge_c" | "moCompVertex_c"));
    !entity || objat(r, q + 2)
}

/// Where a reference curve's tail after its handle block version at `at`
/// ends: sixteen zero bytes, f64 `1`, a flag byte, two i32 `-1` and zero
/// bytes.
fn ref_curve_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let scale = at + REF_CURVE_SCALE_LEAD;
    let ok = r.zeros(at, REF_CURVE_SCALE_LEAD)
        && r.pf64(scale).is_ok_and(|v| v == 1.0)
        && r.byte(scale + 8).is_ok_and(|b| b <= 1)
        && r.ffs(scale + 9, 8);
    let zeros = scale + 17;
    ok.then(|| {
        zeros
            + (0..REF_CURVE_TAIL_ZEROS)
                .take_while(|&z| r.zeros(zeros + z, 1))
                .count()
    })
}

/// The zero bytes between an in-context axis's context component and its i32 `-1`.
const IN_CONTEXT_AXIS_LEAD: usize = 12;
/// The zero bytes between that `-1` and the line.
const IN_CONTEXT_AXIS_GAP: usize = 8;
/// The f64 of an in-context axis's line.
const IN_CONTEXT_AXIS_VALUES: usize = 7;

/// Whether u16 `0`, u16 `0` or `1` and a context component stand at `at`.
fn axis_context_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 2)
        && r.pu16(at + 2).is_ok_and(|w| w <= 1)
        && r.tagged_class_at(at + 4)
            .is_some_and(|c| &**c == "moContextChainComponent_c")
}

/// The reference classes that can follow a reference to an axis or point in place of its
/// backed-up object.
const NEXT_REFERENCES: &[&str] = &[
    "moLineRef_w",
    "moPlaneRef_w",
    "moPointRef_w",
    "moSingleFaceRef_w",
    "moCylinderRef_w",
];

/// `moCompRefAxis_c`, `moCompRefPoint_c`, `moCompRefCurve_c` (`comprefaxis`).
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
        // The owner's selection follows the time stamp.
        return Ok(V::map([
            ("component", V::from(component)),
            ("fid", V::from(fid)),
        ]));
    }
    if !r.st.mate && axis_context_at(r, r.p) {
        // The in-context form: u16 `0`, u16 `0` or `1` and a context component (with the
        // version), twelve zero bytes and i32 `-1`; then u16 `0` before the backed-up object of a
        // sketch's reference, or eight zero bytes, the line (seven f64) and a zero byte.
        let snapshot = r.snapshot();
        r.skip(4);
        let context = r.ptr(None)?;
        let after = r.p + IN_CONTEXT_AXIS_LEAD + 4;
        if r.zeros(r.p, IN_CONTEXT_AXIS_LEAD) && r.ffs(r.p + IN_CONTEXT_AXIS_LEAD, 4) {
            if r.zeros(after, 2) && objat(r, after + 2) {
                r.p = after + 2;
                return Ok(V::map([
                    ("component", V::from(component)),
                    ("fid", V::from(fid)),
                    ("context", V::from(context)),
                ]));
            }
            let end = after + IN_CONTEXT_AXIS_GAP + 8 * IN_CONTEXT_AXIS_VALUES;
            if r.zeros(after, IN_CONTEXT_AXIS_GAP) && r.zeros(end, 1) {
                r.p = after + IN_CONTEXT_AXIS_GAP;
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
    let valued = (r.p + 12..r.p + 40)
        .find(|&q| r.zeros(q - 12, 12) && r.zeros(q + 12, 4) && isver(r, q + 16));
    let two = (r.p..r.p + 40)
        .find(|&q| r.eq(q, &M12345[..8]) && r.zeros(q + 8, 4) && handle_version(r, q + 12))
        .map(|q| q - 4);
    let three = r.find(&m3(), r.p, r.p + 40).or(valued);
    let Some(j) = three.or(two) else {
        return Err(bad("reference axis: no handle block"));
    };
    r.p = j + 12;
    r.expect_zeros(4, "axis u32 0")?;
    let version = r.u32()?;
    let tail =
        ref_curve_tail_end(r, r.p).filter(|_| three.is_none() && reach == REF_CURVE_GEOMETRY_REACH);
    if let Some(end) = tail {
        let flag = r.byte(r.p + REF_CURVE_SCALE_LEAD + 8)?;
        r.p = end;
        return Ok(V::map([
            ("fid", V::from(fid)),
            ("version", V::from(version)),
            ("flag", V::from(flag)),
        ]));
    }
    if three.is_none() {
        if let Some(z) =
            (0..CSEH_NAME_REACH).find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[0xff, 0xfe, 0xff]))
        {
            // Zero bytes and the entity's name in place of the geometry.
            r.skip(z);
            let name = r.cstring()?;
            return Ok(V::map([("fid", V::from(fid)), ("name", V::Str(name))]));
        }
        // Two i32 `-12345` and eight zero bytes before the geometry.
        r.expect_zeros(AXIS_TWO_FORM_ZEROS, "axis zero bytes")?;
    } else if r.eq(r.p, &zeros12_then(&[0xff; 4])) {
        r.skip(16);
        if r.zeros(r.p, 8)
            && r.pf64(r.p + 8).is_ok_and(|v| v == 1.0)
            && r.byte(r.p + 16).is_ok_and(|flag| flag <= 1)
            && r.ffs(r.p + 17, 8)
        {
            // Eight zero bytes, f64 `1`, a flag byte and eight `ff` bytes: the owner's values
            // follow.
            r.skip(REF_CURVE_FLAG_TAIL);
            let flag = r.byte(r.p - 9)?;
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
    let k = (r.p..r.p + 400).find(|&q| objat(r, q) && entity_body_at(r, q));
    match k {
        Some(k) if k - r.p <= reach => {
            r.jump(k)?;
            Ok(V::map([("fid", V::from(fid))]))
        }
        _ if r.zeros(r.p, 4) && !r.zeros(r.p + 4, 8) => {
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
    let Some(run) = reader.find(&M12345, reader.p, reader.p + MATE_REFERENCE_REACH) else {
        return Err(bad("mate reference -12345"));
    };
    reader.p = run + M12345.len();
    reader.expect_zeros(4, "mate reference u32 0")?;
    reader.u32()?;
    reader.expect_zeros(12, "mate reference 12 zero")?;
    let frame = f64s(reader, 4)?;
    reader.expect_zeros(4, "mate reference tail u32 0")?;
    Ok(V::List(vec![V::from(entry), frame]))
}

/// `moSketchBlockInst_c`.
pub(crate) fn blockinst(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class().ok_or(Stop::End(r.p))?;
    let n = feature(r, &c)?;
    if r.zeros(r.p, 2) {
        r.skip(2);
        r.skip(16);
    } else {
        // The definition's reference and words in place of u16 `0` and sixteen bytes.
        let Some(at) = (r.p..r.p + BLOCK_INSTANCE_HEAD_REACH).find(|&q| {
            r.eq(q, &[0, 0, 1, 0]) && isclass(r, q + 4, &["moAbsolutePoint_c"]).unwrap_or(false)
        }) else {
            return Err(bad(format!("block instance head at +{}", r.p)));
        };
        r.p = at;
    }
    r.expect_bytes(&[0, 0, 1, 0], "block instance 0 1")?;
    r.ptr(Some(&["moAbsolutePoint_c"]))?;
    let tail = if isclass(r, r.p + BLOCK_INSTANCE_SHORT_TAIL, &["moSketchBlockInst_c"])? {
        BLOCK_INSTANCE_SHORT_TAIL
    } else {
        BLOCK_INSTANCE_TAIL
    };
    r.skip(tail);
    Ok(n)
}

/// How far a block instance's head can run to the `00 00 01 00` before its insertion point.
const BLOCK_INSTANCE_HEAD_REACH: usize = 48;
/// The bytes after a sketch block instance's insertion point.
const BLOCK_INSTANCE_TAIL: usize = 160;
/// The bytes after the insertion point of a block instance that another block instance follows.
const BLOCK_INSTANCE_SHORT_TAIL: usize = 159;
