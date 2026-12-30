// SPDX-License-Identifier: Apache-2.0
//! Count-bounded neutral attribute rows.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::psb::{array_header, expect, framing, skip_class_ref, ArrayHeader, ArrayHeaderError};
use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Value<'a> {
    Text(&'a [u8]),
    Real(Option<f64>),
    Logical(Option<bool>),
    Integer(Option<i64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Integer {
    Value(u32),
    Null,
}

impl Integer {
    pub(super) const fn value(self) -> Option<u32> {
        match self {
            Self::Value(value) => Some(value),
            Self::Null => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Attribute<'a> {
    pub(crate) name: &'a [u8],
    pub(crate) value: Value<'a>,
    /// The magnitude of the stored owner number.
    pub(crate) owner: Option<u32>,
    /// Whether the stored owner number has a minus sign.
    pub(crate) negative_owner: bool,
    pub(crate) owner_type: Option<u32>,
    pub(crate) unit: &'a [u8],
    pub(crate) offset: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TableUnread {
    pub(crate) cause: Cause,
    pub(crate) why: &'static str,
}

impl TableUnread {
    const fn undecoded(why: &'static str) -> Self {
        Self {
            cause: Cause::Undecoded,
            why,
        }
    }
}

pub(crate) type AttributeTable<'a> = Result<Vec<Option<Attribute<'a>>>, TableUnread>;

pub(crate) fn attributes<'a>(
    ctx: &DecodeContext<'_>,
    mut section: View<'a>,
) -> Result<AttributeTable<'a>, CodecError> {
    const LABEL: &[u8] = b"\xe0\x00attributes\0";
    let mut hits = find_iter(section.window(), LABEL);
    let (Some(offset), None) = (hits.next(), hits.next()) else {
        return Ok(Err(TableUnread::undecoded(
            "the neutral section holds no single attributes field",
        )));
    };
    let header = TableUnread::undecoded("the attributes field holds no object-array header");
    let Some(position) = offset
        .checked_add(LABEL.len())
        .and_then(|end| section.start().checked_add(end))
    else {
        return Ok(Err(header));
    };
    if section.seek(position).is_none() {
        return Ok(Err(header));
    }
    let closes = match section.unread().first() {
        Some(0xf1..=0xf3) => section.skip(1),
        Some(0xf4) => section
            .skip(1)
            .and_then(|()| integer(&mut section)?.value().map(|_| ())),
        _ => Some(()),
    };
    if closes.is_none() {
        return Ok(Err(header));
    }
    let count = match array_header(&mut section, stated) {
        Ok(ArrayHeader { count, .. }) => count,
        Err(ArrayHeaderError::Framing) => return Ok(Err(header)),
        Err(ArrayHeaderError::CountExceedsBytes) => {
            return Ok(Err(TableUnread {
                cause: Cause::Unreadable,
                why: "the attributes array declares more rows than its section holds bytes",
            }));
        }
    };
    let mut rows = ctx.alloc_filled_bounded(count, None, "Creo neutral attribute rows")?;
    if rows.is_empty() {
        return Ok(Ok(rows));
    }
    let row = TableUnread::undecoded(
        "an attribute row does not match the prototype or positional row grammar",
    );
    let Some(first) = prototype(&mut section) else {
        return Ok(Err(row));
    };
    rows[0] = Some(first);
    for slot in rows.iter_mut().skip(1) {
        let Some(value) = positional(&mut section) else {
            return Ok(Err(row));
        };
        *slot = Some(value);
    }
    Ok(Ok(rows))
}

fn prototype<'a>(view: &mut View<'a>) -> Option<Attribute<'a>> {
    let offset = view.position();
    expect(view, b"\xe3\xe0\x0aname\0")?;
    let name = text(view)?;
    expect(view, b"\xe0\x00value\0\xe2\xe0\x01type\0")?;
    let kind = stated(view)?;
    let value = typed_value(view, kind, true)?;
    expect(view, b"\xe0\x01ref_id\0")?;
    framing(view)?;
    let negative_owner = view.unread().first() == Some(&0xf5);
    let owner = integer(view)?.value();
    expect(view, b"\xe0\x01ref_type\0")?;
    let owner_type = integer(view)?.value();
    expect(view, b"\xe0\x0aref_name\0")?;
    text(view)?;
    expect(view, b"\xe0\x0aunit\0")?;
    let unit = text(view)?;
    expect(view, b"\xe0\x01designated\0")?;
    integer(view)?;
    expect(view, b"\xf1\xf7")?;
    stated(view)?;
    Some(Attribute {
        name,
        value,
        owner,
        negative_owner,
        owner_type,
        unit,
        offset,
        end: view.position(),
    })
}

fn positional<'a>(view: &mut View<'a>) -> Option<Attribute<'a>> {
    let offset = view.position();
    expect(view, b"\xe3")?;
    skip_class_ref(view, stated)?;
    let name = text(view)?;
    expect(view, b"\xe2")?;
    let kind = stated(view)?;
    skip_class_ref(view, stated)?;
    let labeled = view.unread().first() == Some(&0xe0);
    let value = typed_value(view, kind, labeled)?;
    if labeled {
        expect(view, b"\xf1\xf7")?;
        stated(view)?;
    }
    let negative_owner = view.unread().first() == Some(&0xf5);
    let owner = integer(view)?.value();
    let owner_type = integer(view)?.value();
    text(view)?;
    let unit = text(view)?;
    integer(view)?;
    Some(Attribute {
        name,
        value,
        owner,
        negative_owner,
        owner_type,
        unit,
        offset,
        end: view.position(),
    })
}

fn typed_value<'a>(view: &mut View<'a>, kind: u32, labeled: bool) -> Option<Value<'a>> {
    if labeled {
        let label: &[u8] = match kind {
            0x32 => b"\xe0\x02value(d_val)\0",
            0x33 => b"\xe0\x0avalue(s_val)\0",
            0x34 => b"\xe0\x01value(i_val)\0",
            0x35 => b"\xe0\x05value(l_val)\0",
            _ => return None,
        };
        expect(view, label)?;
        framing(view)?;
    }
    Some(match kind {
        0x32 => real(view)?,
        0x33 => Value::Text(text(view)?),
        0x34 => Value::Integer(signed_integer(view)?.0),
        0x35 => Value::Logical(match integer(view)? {
            Integer::Value(0) => Some(false),
            Integer::Value(1) => Some(true),
            Integer::Value(_) | Integer::Null => None,
        }),
        _ => return None,
    })
}

pub(crate) fn real(view: &mut View<'_>) -> Option<Value<'static>> {
    let mut probe = *view;
    let head = probe.u8()?;
    let decoded = match head {
        0x07..=0x0e => constant(head),
        0x00..=0x02 => {
            let selector = probe.u8()?;
            let width = usize::from(head).checked_add(1)?;
            let tail = probe.take(width)?;
            constant(selector)
                .or_else(|| {
                    (selector == 0x12)
                        .then(|| crate::scalar::named_constant(0x12))
                        .flatten()
                })
                .and_then(|value| {
                    let mut bits = value.to_bits();
                    for (index, byte) in tail.iter().rev().enumerate() {
                        let shift = u32::try_from(index.checked_mul(8)?).ok()?;
                        bits = (bits & !(0xff_u64.checked_shl(shift)?))
                            | (u64::from(*byte).checked_shl(shift)?);
                    }
                    Some(f64::from_bits(bits))
                })
        }
        _ => crate::scalar::frame_scalar(head, &mut probe),
    };
    let len = match head {
        0x00..=0x02 => usize::from(head).checked_add(3)?,
        0x04..=0x10 | 0x18 => 1,
        0x19..=0x4a => match crate::scalar::grouped_ieee_variant(head)?.1 {
            0 => 8,
            1 | 2 => 3,
            3 => 4,
            4 => 7,
            _ => return None,
        },
        0x4b..=0xdf => 7,
        0xea | 0xee => 4,
        0xeb => 5,
        0xec => 8,
        0xed => 9,
        _ => return None,
    };
    view.skip(len)?;
    Some(Value::Real(decoded.filter(|value| value.is_finite())))
}

fn constant(head: u8) -> Option<f64> {
    matches!(head, 0x04 | 0x07..=0x10)
        .then(|| crate::scalar::named_constant(head))
        .flatten()
}

/// Read an integer that is not null.
pub(super) fn stated(view: &mut View<'_>) -> Option<u32> {
    integer(view)?.value()
}

/// A stored signed integer, `None` for the null byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StoredInteger(pub(crate) Option<i64>);

pub(crate) fn signed_integer(view: &mut View<'_>) -> Option<StoredInteger> {
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        return Some(StoredInteger(None));
    }
    let negative = view.unread().first() == Some(&0xf5);
    if negative {
        view.skip(1)?;
    }
    let value = match view.unread().first()? {
        head @ (0xea | 0xeb) => {
            let width = if *head == 0xea { 3 } else { 4 };
            view.skip(1)?;
            view.take(width)?
                .iter()
                .fold(0_i64, |value, byte| (value << 8) | i64::from(*byte))
        }
        _ => {
            let (value, length) = crate::psb::packed_compact_int(view.unread(), 0)?;
            view.skip(length)?;
            i64::from(value)
        }
    };
    Some(StoredInteger(Some(if negative {
        value.checked_neg()?
    } else {
        value
    })))
}

pub(super) fn integer(view: &mut View<'_>) -> Option<Integer> {
    while view.unread().first() == Some(&0xf5) {
        view.skip(1)?;
    }
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        return Some(Integer::Null);
    }
    if view.unread().first() == Some(&0xeb) {
        view.skip(1)?;
        let [a, b, c, d] = view.array()?;
        return Some(Integer::Value(
            (u32::from(a) << 24) | (u32::from(b) << 16) | (u32::from(c) << 8) | u32::from(d),
        ));
    }
    let (value, end) = crate::psb::packed_compact_int(view.unread(), 0)?;
    view.skip(end)?;
    Some(Integer::Value(value))
}

pub(crate) fn text<'a>(view: &mut View<'a>) -> Option<&'a [u8]> {
    if view.unread().first() == Some(&0xe1) {
        view.skip(1)?;
        return Some(&[]);
    }
    let len = view.unread().iter().position(|byte| *byte == 0)?;
    let text = view.take(len)?;
    view.skip(1)?;
    Some(text)
}

#[cfg(test)]
mod tests;
