// SPDX-License-Identifier: Apache-2.0
//! Context-independent PSB tokens and primitive numeric encodings.
//!
//! [`tokens`] walks forms whose lengths are known without a parent record
//! grammar. [`compact_int`], [`reference_id`], and [`short_form_float`] decode
//! primitive values. Unknown and truncated input remains explicit in the token
//! stream.
#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::assemble_f64_be;
use cadmpeg_core::decode::{BoundedCount, View};

/// Structural token bytes ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#22-structural-tokens)).
pub(crate) mod token {
    pub(crate) const NAMED_RECORD: u8 = 0xe0;
    pub(crate) const ARRAY_OPEN: u8 = 0xf8;
    pub(crate) const SCALAR_BODY: u8 = 0xf9;
    /// The header of a `local_sys` body: four rows of three slots.
    pub(crate) const LOCAL_SYSTEM_PREFIX: [u8; 3] = [SCALAR_BODY, 4, 3];
    pub(crate) const ENTITY_REF: u8 = 0xf7;
    pub(crate) const ARRAY_CLOSE: u8 = 0xfb;
    pub(crate) const COMPOUND_OPEN: u8 = 0xe2;
    pub(crate) const COMPOUND_CLOSE: u8 = 0xe3;
}

/// Pass over `byte` when it is next. Return whether it was.
pub(crate) fn consume_if(view: &mut View<'_>, byte: u8) -> Option<bool> {
    let present = view.unread().first() == Some(&byte);
    if present {
        view.skip(1)?;
    }
    Some(present)
}

/// The offset after a `0x18` zero byte at `offset` whose continuation
/// `followed` accepts.
pub(crate) fn zero_prefix(
    data: &[u8],
    offset: usize,
    followed: impl FnOnce(usize) -> bool,
) -> Option<usize> {
    (data.get(offset) == Some(&0x18))
        .then(|| offset.checked_add(1))
        .flatten()
        .filter(|&next| followed(next))
}

pub(crate) fn framing(view: &mut View<'_>) -> Option<()> {
    consume_if(view, 0xf1).map(|_| ())
}

pub(crate) fn compact(view: &mut View<'_>) -> Option<u32> {
    let local = view.read_len();
    let (value, end) = packed_compact_int(view.window(), local)?;
    view.seek(view.start().checked_add(end)?)?;
    Some(value)
}

pub(crate) fn complete_compact(view: &mut View<'_>) -> Option<u32> {
    let (value, end) = compact_int(view.window(), view.position())?;
    view.seek(end)?;
    Some(value)
}

/// Read the identity of an entity reference, after its `f7`.
pub(crate) fn reference(view: &mut View<'_>) -> Option<u32> {
    let (value, end) = reference_id(view.window(), view.read_len()).ok()?;
    view.seek(view.start().checked_add(end)?)?;
    Some(value)
}

/// Pass over an optional class reference `f7 <class>`.
pub(crate) fn skip_class_ref(
    view: &mut View<'_>,
    integer: fn(&mut View<'_>) -> Option<u32>,
) -> Option<()> {
    if consume_if(view, token::ENTITY_REF)? {
        integer(view)?;
    }
    Some(())
}

pub(crate) fn expect(view: &mut View<'_>, bytes: &[u8]) -> Option<()> {
    (view.take(bytes.len())? == bytes).then_some(())
}

pub(crate) type ArrayPrefix<'a> = (u32, Option<(u32, &'a [u8])>, usize);

/// The count of the array head `f8 <count>` at `offset`, and the offset after it.
pub(crate) fn array_count_at(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    (data.get(offset) == Some(&token::ARRAY_OPEN)).then_some(())?;
    compact_int(data, offset.checked_add(1)?)
}

pub(crate) fn array_count_and_entity_ref(payload: &[u8], cursor: usize) -> Option<ArrayPrefix<'_>> {
    let (count, mut cursor) = array_count_at(payload, cursor)?;
    let entity_ref = if payload.get(cursor) == Some(&token::ENTITY_REF) {
        let start = cursor;
        let (value, next) = entity_ref(payload, cursor)?;
        cursor = next;
        Some((value, payload.get(start..next)?))
    } else {
        None
    };
    Some((count, entity_ref, cursor))
}

pub(crate) fn expand_compact_slot_code(byte: u8) -> Option<&'static [Option<u32>]> {
    match byte {
        0xe4 => Some(&[Some(1)]),
        0xe5 => Some(&[Some(0), Some(0)]),
        0xe6 => Some(&[Some(0), Some(0), Some(0)]),
        0xf6 => Some(&[None]),
        _ => None,
    }
}

pub(crate) struct ArrayHeader {
    pub(crate) count: BoundedCount,
    pub(crate) class: u32,
}

/// The header `f8 <count> f7 <class> fb` as stored. The caller compares the
/// count with the bytes that hold the elements.
pub(crate) struct RawArrayHeader<'a> {
    pub(crate) count: u32,
    pub(crate) class: u32,
    /// The stored bytes `f7 <class>`.
    pub(crate) class_bytes: &'a [u8],
}

pub(crate) fn raw_array_header<'a>(
    view: &mut View<'a>,
    count: fn(&mut View<'_>) -> Option<u32>,
    class: fn(&mut View<'_>) -> Option<u32>,
) -> Option<RawArrayHeader<'a>> {
    let count = array_count(view, count)?;
    let stored = view.unread();
    let class = array_class(view, class)?;
    let class_bytes = stored.get(
        ..stored
            .len()
            .checked_sub(view.unread().len().checked_add(1)?)?,
    )?;
    Some(RawArrayHeader {
        count,
        class,
        class_bytes,
    })
}

pub(crate) fn array_count(
    view: &mut View<'_>,
    integer: fn(&mut View<'_>) -> Option<u32>,
) -> Option<u32> {
    expect(view, &[token::ARRAY_OPEN])?;
    integer(view)
}

pub(crate) fn array_class(
    view: &mut View<'_>,
    integer: fn(&mut View<'_>) -> Option<u32>,
) -> Option<u32> {
    expect(view, &[token::ENTITY_REF])?;
    let class = integer(view)?;
    expect(view, &[token::ARRAY_CLOSE])?;
    Some(class)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayHeaderError {
    /// The bytes are not an object-array header.
    Framing,
    /// The header declares more elements than bytes follow it.
    CountExceedsBytes,
}

pub(crate) fn array_header(
    view: &mut View<'_>,
    integer: fn(&mut View<'_>) -> Option<u32>,
) -> Result<ArrayHeader, ArrayHeaderError> {
    let count = array_count(view, integer).ok_or(ArrayHeaderError::Framing)?;
    let count = view
        .counted(u64::from(count), 1)
        .ok_or(ArrayHeaderError::CountExceedsBytes)?;
    let class = array_class(view, integer).ok_or(ArrayHeaderError::Framing)?;
    Ok(ArrayHeader { count, class })
}

/// Skip an optional single-byte wrapper in `singles` or two-byte `f4 <sub>`
/// wrapper with `sub` in `f4_subs`.
pub(crate) fn skip_wrapper(view: &mut View<'_>, singles: &[u8], f4_subs: &[u8]) -> Option<()> {
    match view.unread() {
        [byte, ..] if singles.contains(byte) => view.skip(1),
        [0xf4, sub, ..] if f4_subs.contains(sub) => view.skip(2),
        _ => Some(()),
    }
}

/// Read the header of an annotation array after an optional `f1`, `f2`, `f3`, or
/// `f4 04`, and pass over the null elements before its first element. Return the
/// header and the number of those null elements.
pub(crate) fn annotation_array(view: &mut View<'_>) -> Option<(ArrayHeader, usize)> {
    skip_wrapper(view, &[0xf1, 0xf2, 0xf3], &[0x04])?;
    let header = array_header(view, compact).ok()?;
    let mut nulls = 0_usize;
    while view.unread().first() == Some(&0xe1) {
        view.skip(1)?;
        nulls = nulls.checked_add(1)?;
        (nulls <= header.count.get()).then_some(())?;
    }
    Some((header, nulls))
}

pub(crate) fn exactly_one_match(region: &[u8], needle: &[u8]) -> Option<usize> {
    let first = cadmpeg_core::bytes::find(region, needle)?;
    cadmpeg_core::bytes::find_from(region, needle, first.checked_add(1)?)
        .is_none()
        .then_some(first)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) offset: usize,
    pub(crate) length: usize,
    pub(crate) kind: TokenKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A PSB compact integer ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#21-compact-integers)): `0x00..=0x7f` one byte, or
    /// `0x80..=0xbf XX` two bytes big-endian.
    CompactInt,
    /// A 3-byte short-form float token ([spec §3.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#23-scalar-tokens)): `<prefix> XX YY`.
    ShortFloat,
    /// A seven-byte subunit float token beginning with `0x5e`.
    SevenByteFloat,
    /// An 8-byte world-coordinate token whose leading byte is `0x46`
    /// (positive) or `0x2d` (negative).
    WorldCoordinate,
    NamedRecord,
    EntityReference,
    ArrayOpen,
    ScalarBody,
    /// An array close byte, `0xfb`.
    ArrayClose,
    /// A nested compound-body opener or continuation byte, `0xe2`.
    CompoundOpen,
    /// A compound close or row terminator byte, `0xe3`, whose exact role
    /// depends on the enclosing record grammar.
    CompoundClose,
    /// A recognized single-byte structural marker outside the primary token
    /// set ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#22-structural-tokens)), such as `0xe1`, `0xe4`, `0xe5`, `0xe6`, `0xe8`,
    /// `0xf1`, `0xf2`, `0xf3`, `0xf5`, or `0xf6`. The wrapped byte is the raw
    /// marker value.
    OtherStructural(u8),
    Unknown(u8),
    Truncated(u8),
}

pub(crate) fn tokens(data: &[u8]) -> impl Iterator<Item = Token> + '_ {
    let mut offset = Some(0_usize);
    std::iter::from_fn(move || {
        let current = offset?;
        let token = token_at(data, current)?;
        offset = current.checked_add(token.length);
        Some(token)
    })
}

pub(crate) fn token_at(data: &[u8], offset: usize) -> Option<Token> {
    let &head = data.get(offset)?;
    let remaining = data.len().checked_sub(offset)?;
    let (length, kind) = match head {
        token::NAMED_RECORD => match offset
            .checked_add(2)
            .and_then(|start| data.get(start..))
            .and_then(|rest| rest.iter().position(|&b| b == 0))
        {
            Some(name_len) => (name_len.checked_add(3)?, TokenKind::NamedRecord),
            None => (remaining, TokenKind::Truncated(head)),
        },
        token::ENTITY_REF => match offset.checked_add(1).map(|start| reference_id(data, start)) {
            Some(Ok((_, end))) => (end.checked_sub(offset)?, TokenKind::EntityReference),
            _ => (remaining, TokenKind::Truncated(head)),
        },
        token::ARRAY_OPEN => match offset
            .checked_add(1)
            .and_then(|start| compact_int(data, start))
        {
            Some((_, end)) => (end.checked_sub(offset)?, TokenKind::ArrayOpen),
            None => (remaining, TokenKind::Truncated(head)),
        },
        token::SCALAR_BODY => {
            match offset
                .checked_add(1)
                .and_then(|start| compact_int(data, start))
                .and_then(|(_, end)| compact_int(data, end))
            {
                Some((_, end)) => (end.checked_sub(offset)?, TokenKind::ScalarBody),
                None => (remaining, TokenKind::Truncated(head)),
            }
        }
        token::ARRAY_CLOSE => (1, TokenKind::ArrayClose),
        token::COMPOUND_OPEN => (1, TokenKind::CompoundOpen),
        token::COMPOUND_CLOSE => (1, TokenKind::CompoundClose),
        0x29 | 0x2a | 0x2e | 0x2f | 0x42 | 0x43 | 0x47 | 0x48 => {
            if offset.checked_add(3).is_some_and(|end| end <= data.len()) {
                (3, TokenKind::ShortFloat)
            } else {
                (remaining, TokenKind::Truncated(head))
            }
        }
        0x5e => {
            if offset.checked_add(7).is_some_and(|end| end <= data.len()) {
                (7, TokenKind::SevenByteFloat)
            } else {
                (remaining, TokenKind::Truncated(head))
            }
        }
        0x46 | 0x2d if offset.checked_add(8).is_some_and(|end| end <= data.len()) => {
            (8, TokenKind::WorldCoordinate)
        }
        0x46 | 0x2d => (remaining, TokenKind::Truncated(head)),
        0..=0xbf => match compact_int(data, offset) {
            Some((_, end)) => (end.checked_sub(offset)?, TokenKind::CompactInt),
            None => (remaining, TokenKind::Truncated(head)),
        },
        0xe1 | 0xe4 | 0xe5 | 0xe6 | 0xe8 | 0xf1 | 0xf2 | 0xf3 | 0xf5 | 0xf6 => {
            (1, TokenKind::OtherStructural(head))
        }
        _ => (1, TokenKind::Unknown(head)),
    };
    Some(Token {
        offset,
        length,
        kind,
    })
}

/// The PSB compact integer at `offset`, and the offset after it
/// ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#21-compact-integers)).
///
/// - `0x00..=0x7f`: one-byte direct value.
/// - `0x80..=0xbf XX`: two-byte big-endian `((head - 0x80) << 8) | XX`.
///
/// `0xc0..=0xff` are control bytes and state no integer.
pub(crate) fn compact_int(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    let &head = data.get(offset)?;
    match head {
        0..=0x7f => Some((u32::from(head), offset.checked_add(1)?)),
        0x80..=0xbf => {
            let &tail = data.get(offset.checked_add(1)?)?;
            Some((
                (u32::from(head & 0x3f) << 8) | u32::from(tail),
                offset.checked_add(2)?,
            ))
        }
        _ => None,
    }
}

/// The compact integer at `offset`, or `None` for the null token `f6`, and the
/// offset after it.
pub(crate) fn nullable_compact_int(data: &[u8], offset: usize) -> Option<(Option<u32>, usize)> {
    if data.get(offset) == Some(&0xf6) {
        return Some((None, offset.checked_add(1)?));
    }
    let (value, next) = compact_int(data, offset)?;
    Some((Some(value), next))
}

pub(crate) fn canonical_packed_int(payload: &[u8], offset: usize) -> Option<(u32, usize)> {
    matches!(payload.get(offset), Some(0xc0..=0xdf)).then_some(())?;
    let (value, end) = packed_compact_int(payload, offset)?;
    (value >= 0x4000).then_some((value, end))
}

pub(crate) fn packed_compact_int(payload: &[u8], offset: usize) -> Option<(u32, usize)> {
    match *payload.get(offset)? {
        head @ 0xc0..=0xdf => {
            let high = u32::from(*payload.get(offset.checked_add(1)?)?);
            let low = u32::from(*payload.get(offset.checked_add(2)?)?);
            Some((
                (u32::from(head & 0x1f) << 16) | (high << 8) | low,
                offset.checked_add(3)?,
            ))
        }
        _ => compact_int(payload, offset),
    }
}

/// How many times the run token at `offset` repeats the value before it, and the
/// offset after the token.
///
/// `e4..=e6` repeat it one to three times. `e7` asks `read_count`, because the
/// lanes that carry a count do not store it the same way. A count of zero is
/// no run.
pub(crate) fn repeat_run(
    data: &[u8],
    offset: usize,
    read_count: impl FnOnce(&[u8], usize) -> Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    let next = offset.checked_add(1)?;
    match *data.get(offset)? {
        head @ 0xe4..=0xe6 => Some((usize::from(head.checked_sub(0xe3)?), next)),
        0xe7 => {
            let (count, end) = read_count(data, next)?;
            (count > 0).then_some((count, end))
        }
        _ => None,
    }
}

/// The `e7` count as a compact integer, and the offset after it.
pub(crate) fn compact_repeat_count(data: &[u8], offset: usize) -> Option<(usize, usize)> {
    let (count, end) = compact_int(data, offset)?;
    Some((usize::try_from(count).ok()?, end))
}

/// The `e7` count as a packed compact integer, and the offset after it.
pub(crate) fn packed_repeat_count(data: &[u8], offset: usize) -> Option<(usize, usize)> {
    let (count, end) = packed_compact_int(data, offset)?;
    Some((usize::try_from(count).ok()?, end))
}

/// The `e7` count as a reference id, and the offset after it.
pub(crate) fn reference_repeat_count(data: &[u8], offset: usize) -> Option<(usize, usize)> {
    let (count, end) = reference_id(data, offset).ok()?;
    Some((usize::try_from(count).ok()?, end))
}

/// `count` integers that `read` takes at `offset`, and the offset after them. A
/// run token repeats the integer before it.
pub(crate) fn int_run(
    data: &[u8],
    mut offset: usize,
    count: usize,
    read: impl Fn(&[u8], usize) -> Option<(u32, usize)>,
) -> Option<(Vec<u32>, usize)> {
    let mut values = Vec::new();
    while values.len() < count {
        if let Some((repeats, end)) = repeat_run(data, offset, compact_repeat_count) {
            let previous = *values.last()?;
            (repeats <= count.checked_sub(values.len())?).then_some(())?;
            for _ in 0..repeats {
                values.push(previous);
            }
            offset = end;
        } else {
            let (value, end) = read(data, offset)?;
            values.push(value);
            offset = end;
        }
    }
    Some((values, offset))
}

/// Whether the bytes are exactly one complete entity reference.
pub(crate) fn is_entity_reference(bytes: &[u8]) -> bool {
    entity_ref(bytes, 0).is_some_and(|(_, end)| end == bytes.len())
}

/// The entity reference `f7 <id>` at `offset`, and the offset after it.
pub(crate) fn entity_ref(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    (data.get(offset) == Some(&token::ENTITY_REF)).then_some(())?;
    reference_id(data, offset.checked_add(1)?).ok()
}

/// The offset after the entity reference at `offset`, or `offset` when another
/// token is there.
pub(crate) fn skip_entity_ref(data: &[u8], offset: usize) -> Option<usize> {
    if data.get(offset) != Some(&token::ENTITY_REF) {
        return Some(offset);
    }
    entity_ref(data, offset).map(|(_, end)| end)
}

/// The offset of `byte` when it is at `offset` or after the one entity
/// reference there.
pub(crate) fn skip_entity_ref_before(data: &[u8], offset: usize, byte: u8) -> Option<usize> {
    skip_entity_ref(data, offset).filter(|&end| data.get(end) == Some(&byte))
}

/// The first offset in `start..end` at which one of `labels` begins, or `end`.
pub(crate) fn first_label_in(data: &[u8], labels: &[&[u8]], start: usize, end: usize) -> usize {
    labels
        .iter()
        .filter_map(|label| cadmpeg_core::bytes::find_from(data, label, start))
        .fold(end, usize::min)
}

/// The labels that open the geometry arrays of a section.
pub(crate) const GEOMETRY_ARRAY_LABELS: [&[u8]; 4] = [
    b"crv_array\0",
    b"lo_array\0",
    b"qlt_array\0",
    b"srf_array\0",
];

/// An identifier in the canonical [`reference_id`] form, or in the packed form
/// `c0..df XX YY` when the two-byte form cannot hold its value.
pub(crate) fn wide_reference_id(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    match data.get(offset)? {
        0xc0..=0xdf => packed_compact_int(data, offset).filter(|&(value, _)| value >= 0x4000),
        _ => reference_id(data, offset).ok(),
    }
}

pub(crate) fn reference_id(data: &[u8], offset: usize) -> Result<(u32, usize), &'static str> {
    let Some(&head) = data.get(offset) else {
        return Err("reference id is truncated");
    };
    if head >= 0xc0 {
        return Err("control byte cannot start a reference id");
    }
    let Some((value, end)) = compact_int(data, offset) else {
        return Err("two-byte reference id is truncated");
    };
    if head >= 0x80 && value < 0x80 {
        return Err("reference id uses a non-canonical two-byte form");
    }
    Ok((value, end))
}

/// 3-byte short-form float prefix table ([spec §3.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#23-scalar-tokens)): `prefix -> (ieee_byte0,
/// repeat_fill)`. Repeat-fill tokens fill the 6-byte IEEE tail with the third
/// byte repeated; the others place the third byte then five zero bytes.
///
/// The pairs are `0x19` apart and encode sign/exponent mirror: `(0x29,0x42)`
/// and `(0x2a,0x43)` are `3F/BF`; `(0x2e,0x47)` and `(0x2f,0x48)` are `40/C0`.
const fn short_form_spec(prefix: u8) -> Option<(u8, bool)> {
    match prefix {
        0x29 => Some((0x3f, true)),
        0x2a => Some((0x3f, false)),
        0x2e => Some((0x40, true)),
        0x2f => Some((0x40, false)),
        0x42 => Some((0xbf, true)),
        0x43 => Some((0xbf, false)),
        0x47 => Some((0xc0, true)),
        0x48 => Some((0xc0, false)),
        _ => None,
    }
}

pub(crate) fn is_short_form_float(prefix: u8) -> bool {
    short_form_spec(prefix).is_some()
}

/// Decode a 3-byte short-form float at `offset` ([spec §3.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#23-scalar-tokens)). Returns
/// `Some((value, new_offset))` when the prefix is a known short-form opener and
/// three bytes are available; `None` otherwise.
///
/// The token `<prefix> XX YY` reconstructs the IEEE-754 `double` whose bytes are
/// `(byte0, XX, fill…)`, where `byte0` and the fill mode come from the prefix.
/// Byte-exact against the spec's worked examples (e.g. `2f 43 00 = 38.0`,
/// `29 eb 33 = 0.85`, `48 22 00 = -9.0`).
pub(crate) fn short_form_float(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let (byte0, repeat) = short_form_spec(*data.get(offset)?)?;
    let xx = *data.get(offset.checked_add(1)?)?;
    let yy = *data.get(offset.checked_add(2)?)?;
    let mut ieee = [0u8; 8];
    ieee[0] = byte0;
    ieee[1] = xx;
    if repeat {
        for b in ieee.iter_mut().skip(2) {
            *b = yy;
        }
    } else {
        ieee[2] = yy;
    }
    // Reconstructed IEEE-754 bytes, not a contiguous file window: byte0 comes
    // from the prefix table, then XX and a fill derived from YY.
    Some((assemble_f64_be(ieee), offset.checked_add(3)?))
}

pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn take_with<T>(
        &mut self,
        decode: impl FnOnce(&'a [u8], usize) -> Option<(T, usize)>,
    ) -> Option<T> {
        let (value, next) = decode(self.data, self.pos)?;
        self.pos = next;
        Some(value)
    }

    pub(crate) fn take_slice_if(&mut self, prefix: &[u8]) -> bool {
        if self
            .data
            .get(self.pos..)
            .is_some_and(|tail| tail.starts_with(prefix))
        {
            if let Some(next) = self.pos.checked_add(prefix.len()) {
                self.pos = next;
                true
            } else {
                false
            }
        } else {
            false
        }
    }
}

/// Byte length of the named-record header starting at `offset` (`e0 <type<=0x24> <ident>\0`).
pub(crate) fn named_record_length(body: &[u8], offset: usize) -> Option<usize> {
    (body.get(offset) == Some(&token::NAMED_RECORD)).then_some(())?;
    let field_type = *body.get(offset.checked_add(1_usize)?)?;
    (field_type <= 0x24).then_some(())?;
    let name = body.get(offset.checked_add(2_usize)?..)?;
    let name_len = name.iter().take(96).position(|byte| *byte == 0)?;
    let name = name.get(..name_len)?;
    (!name.is_empty()
        && name[0].is_ascii_alphabetic()
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'(' | b')')))
    .then_some(name_len.checked_add(3_usize)?)
}

/// First offset in `from..end` that begins a complete named-record header fitting inside `end`.
pub(crate) fn next_named_record_header(payload: &[u8], from: usize, end: usize) -> Option<usize> {
    let limit = end.min(payload.len());
    let mut cursor = from;
    while cursor < limit {
        let offset = payload
            .get(cursor..limit)?
            .iter()
            .position(|byte| *byte == token::NAMED_RECORD)?;
        let at = cursor.checked_add(offset)?;
        if named_record_length(payload, at)
            .is_some_and(|length| at.checked_add(length).is_some_and(|end| end <= limit))
        {
            return Some(at);
        }
        cursor = at.checked_add(1_usize)?;
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_control_byte_or_a_cut_integer_is_no_compact_integer() {
        for head in 0xc0..=0xff {
            assert_eq!(super::compact_int(&[head, 0x01], 0), None);
        }
        assert_eq!(super::compact_int(&[0x81], 0), None);
        assert_eq!(super::compact_int(&[], 0), None);
    }

    #[test]
    fn a_run_token_repeats_the_integer_before_it() {
        let run = |bytes: &[u8], count| super::int_run(bytes, 0, count, super::compact_int);
        assert_eq!(run(&[0x03, 0xe4], 2), Some((vec![3, 3], 2)));
        assert_eq!(
            run(&[0x81, 0x00, 0xe6, 0x05, 0xe7, 0x02], 7),
            Some((vec![256, 256, 256, 256, 5, 5, 5], 6))
        );
        assert_eq!(run(&[0xe4, 0x03], 2), None);
        assert_eq!(run(&[0x03, 0xe5], 2), None);
        assert_eq!(run(&[0x03, 0xe7, 0x00], 2), None);
    }

    #[test]
    fn a_run_token_asks_the_caller_how_to_read_e7() {
        let byte = |data: &[u8], offset: usize| {
            let count = usize::from(*data.get(offset)?);
            Some((count, offset.checked_add(1)?))
        };
        assert_eq!(super::repeat_run(&[0xe4], 0, byte), Some((1, 1)));
        assert_eq!(super::repeat_run(&[0xe5], 0, byte), Some((2, 1)));
        assert_eq!(super::repeat_run(&[0xe6], 0, byte), Some((3, 1)));
        assert_eq!(super::repeat_run(&[0xe7, 0x04], 0, byte), Some((4, 2)));
        assert_eq!(super::repeat_run(&[0xe7, 0x00], 0, byte), None);
        assert_eq!(super::repeat_run(&[0xe7, 0x04], 0, |_, _| None), None);
        assert_eq!(super::repeat_run(&[0x05], 0, byte), None);
    }

    #[test]
    fn packed_compact_integer_extends_only_its_identity_lanes() {
        assert_eq!(
            super::packed_compact_int(&[0xc0, 0x40, 0], 0),
            Some((16_384, 3))
        );
        assert_eq!(
            super::packed_compact_int(&[0xdf, 0xff, 0xff], 0),
            Some((2_097_151, 3))
        );
        assert_eq!(super::packed_compact_int(&[0xc0, 0x40], 0), None);
        assert_eq!(super::packed_compact_int(&[0xe0, 0, 0], 0), None);
        assert_eq!(
            super::reference_id(&[0xc0, 0x40, 0], 0),
            Err("control byte cannot start a reference id")
        );
    }
    use super::{reference_id, short_form_float, tokens, wide_reference_id, Token, TokenKind};

    #[test]
    fn wide_reference_ids_pack_only_values_beyond_the_two_byte_form() {
        assert_eq!(wide_reference_id(&[0x7f], 0), Some((127, 1)));
        assert_eq!(wide_reference_id(&[0xbf, 0xff], 0), Some((16_383, 2)));
        assert_eq!(wide_reference_id(&[0xc0, 0x40, 0], 0), Some((16_384, 3)));
        assert_eq!(wide_reference_id(&[0xc0, 0x3f, 0xff], 0), None);
        assert_eq!(wide_reference_id(&[0xc0, 0x40], 0), None);
        assert_eq!(wide_reference_id(&[0x80, 0x7f], 0), None);
        assert_eq!(wide_reference_id(&[0xe1], 0), None);
    }

    #[test]
    fn reference_ids_are_canonical_and_strict() {
        assert_eq!(reference_id(&[0x7f], 0), Ok((127, 1)));
        assert_eq!(reference_id(&[0x80, 0x80], 0), Ok((128, 2)));
        assert!(reference_id(&[0x80, 0x7f], 0).is_err());
        assert!(reference_id(&[0xc0], 0).is_err());
        assert!(reference_id(&[0x81], 0).is_err());
    }

    #[test]
    fn token_walker_preserves_boundaries_and_unknown_bytes() {
        let payload = [
            0xe0, 0x22, b'p', 0, 0xf8, 0x81, 0x02, 0x2f, 0x43, 0x00, 0xf7, 0x80, 0x80, 0xcc,
        ];
        assert_eq!(
            tokens(&payload).collect::<Vec<_>>(),
            vec![
                Token {
                    offset: 0,
                    length: 4,
                    kind: TokenKind::NamedRecord
                },
                Token {
                    offset: 4,
                    length: 3,
                    kind: TokenKind::ArrayOpen
                },
                Token {
                    offset: 7,
                    length: 3,
                    kind: TokenKind::ShortFloat
                },
                Token {
                    offset: 10,
                    length: 3,
                    kind: TokenKind::EntityReference
                },
                Token {
                    offset: 13,
                    length: 1,
                    kind: TokenKind::Unknown(0xcc)
                },
            ]
        );
    }

    #[test]
    fn short_form_float_worked_examples() {
        let cases: &[(&[u8], f64)] = &[
            (&[0x2f, 0x43, 0x00], 38.0),
            (&[0x2f, 0x20, 0x00], 8.0),
            (&[0x48, 0x22, 0x00], -9.0),
            (&[0x29, 0xeb, 0x33], 0.85),
            (&[0x47, 0x25, 0xcc], -10.9),
            (&[0x2a, 0xe8, 0x00], 0.75),
            (&[0x2a, 0xf4, 0x00], 1.25),
            (&[0x2e, 0x08, 0x00], 3.0),
        ];
        for (bytes, expected) in cases {
            let (val, next) = short_form_float(bytes, 0).expect("known short form");
            assert_eq!(next, 3);
            assert!(
                (val - expected).abs() < 1.0e-9,
                "decoding {bytes:02x?}: got {val}, want {expected}"
            );
        }
    }

    #[test]
    fn token_walker_exposes_incomplete_compact_heads() {
        for (bytes, head) in [
            (&[0xf8, 0x81][..], 0xf8),
            (&[0xf9, 1, 0x81][..], 0xf9),
            (&[0x81][..], 0x81),
        ] {
            let tokens: Vec<_> = tokens(bytes).collect();
            assert_eq!(tokens.len(), 1);
            assert_eq!(tokens[0].kind, TokenKind::Truncated(head));
            assert_eq!(tokens[0].length, bytes.len());
        }
    }
}
