// SPDX-License-Identifier: Apache-2.0
//! The root of an assembly's configuration stream and the entries that it
//! lists, of which the components are the ones with a placement.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use super::classes::{Classes, Kind, Opener};
use super::text::{has, tag, tag_before, text, Tag};
use crate::layout::listed_component_box as stored_box;
use crate::layout::listed_component_box_absent as box_absent;
use crate::layout::listed_component_comment_tail as comment_tail;
use crate::layout::listed_component_comment_tail_short as short_comment_tail;
use crate::layout::listed_component_configuration_tail as configuration_tail;
use crate::layout::listed_component_document_tail as document_tail;
use crate::layout::listed_component_placement as straight;
use crate::layout::listed_component_placement_turned as turned;
use crate::layout::listed_entry_message_tail as message_tail;
use crate::layout::listed_entry_name_tail as name_tail;
use crate::layout::listed_entry_name_tail_short as short_name_tail;
use crate::layout::listed_root_tail as root_tail;
use crate::layout::listed_root_tail_short as short_root_tail;
use crate::layout::mfc_new_class_header as header;
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::mfc_string::MARKER;

use super::super::EPS_PLACEMENT_SIMILARITY;

const NAME_CLASS: &str = "moNodeName_c";
/// What stands between the configuration name and the number of a flexible
/// sub-assembly.
const FLEXIBLE: &str = "-_flexible";
/// The class of the units of the root, which follow its entries.
const UNITS_CLASS: &str = "moUnitsTable_c";
/// The `swVersion` from which a named object has a u32 more after its
/// identifier (`docs/formats/sldprt.md` §2).
const WIDE_NAME_VERSION: u32 = 6000;
/// The high byte of the first word after an object name, without the bit that
/// `c0` adds to `40`.
const NAMED: u8 = 0x40;
const NAMED_MASK: u8 = 0x7f;
/// The two values of the mark byte before a placement.
const PLACEMENT_MARKS: [u8; 2] = [0, 2];
/// The flags of the component group of the root, and of a message string.
const ABSENT: u8 = 0;
const PRESENT: u8 = 1;

/// The assembly's own node.
pub(super) struct Root {
    pub(super) name: String,
    /// How many entries the assembly lists.
    pub(super) stated: usize,
    /// Where the first entry starts.
    first: usize,
}

/// One entry of the list of the root.
pub(super) struct Entry {
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) kind: Kind,
    pub(super) placed: Option<Placed>,
}

pub(super) struct Placed {
    pub(super) transform: Transform,
    /// The number of the document object, when the record refers to one.
    pub(super) document: Option<u32>,
    pub(super) configuration: String,
    /// Whether the component is a flexible sub-assembly.
    pub(super) flexible: bool,
    pub(super) stamp: Option<u32>,
}

/// The root node: the first object of its class.
pub(super) fn root(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    version: u32,
) -> Result<Option<Root>, CodecError> {
    let Some((_, at)) = declared(payload, 0, NAME_CLASS) else {
        return Ok(None);
    };
    let Some((name, end)) = text(ctx, payload, at)? else {
        return Ok(None);
    };
    let (form, group, count, first) = if version >= WIDE_NAME_VERSION {
        (
            root_tail::FORM,
            root_tail::LISTS,
            root_tail::COUNT,
            root_tail::LEN,
        )
    } else {
        (
            short_root_tail::FORM,
            short_root_tail::LISTS,
            short_root_tail::COUNT,
            short_root_tail::LEN,
        )
    };
    let Some(form_at) = end.checked_add(form) else {
        return Ok(None);
    };
    if !is_named(payload, form_at) {
        return Ok(None);
    }
    let Some(group_at) = end.checked_add(group) else {
        return Ok(None);
    };
    let stated = match View::u32_le_at(payload, group_at) {
        Some(lists) if lists == u32::from(ABSENT) => 0,
        Some(lists) if lists == u32::from(PRESENT) => {
            let Some(count_at) = end.checked_add(count) else {
                return Ok(None);
            };
            let Some(stated) = View::u16_le_at(payload, count_at) else {
                return Ok(None);
            };
            usize::from(stated)
        }
        _ => return Ok(None),
    };
    let Some(first_at) = end.checked_add(first) else {
        return Ok(None);
    };
    Ok(Some(Root {
        name,
        stated,
        first: first_at,
    }))
}

/// Where the first declaration of `class` from `from` on starts and ends.
pub(super) fn declared(payload: &[u8], from: usize, class: &str) -> Option<(usize, usize)> {
    let start = from
        .checked_add(find(payload.get(from..)?, class.as_bytes())?)?
        .checked_sub(header::LEN)?;
    let (tag, end) = tag(payload, start)?;
    (tag == Tag::Declaration(class)).then_some((start, end))
}

fn is_named(payload: &[u8], at: usize) -> bool {
    payload
        .get(at)
        .is_some_and(|byte| byte & NAMED_MASK == NAMED)
}

/// The entries of `root`: the named objects up to the units of the root that
/// have a class tag. `None` when no units end them. The scan goes on behind
/// each entry that it has read.
pub(super) fn entries(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    root: &Root,
    version: u32,
) -> Result<Option<Vec<Entry>>, CodecError> {
    let mut at = root.first;
    let Some(payload) =
        declared(payload, at, UNITS_CLASS).and_then(|(units, _)| payload.get(..units))
    else {
        return Ok(None);
    };
    let mut found = Vec::new();
    let mut classes = Classes::default();
    while let Some(marker) = payload.get(at..).and_then(|rest| find(rest, &MARKER)) {
        let Some(name) = at.checked_add(marker) else {
            break;
        };
        let Some(next) = name.checked_add(1) else {
            break;
        };
        at = next;
        if let Some((opener, entry, end)) = entry(ctx, payload, name, version)? {
            ctx.charge_entities(1, "read SolidWorks listed component")?;
            found.push((classes.opened(opener, entry.placed.is_some()), entry));
            at = end;
        }
    }
    let entries = found.into_iter().map(|(opened, mut entry)| {
        entry.kind = classes.kind(opened);
        entry
    });
    Ok(Some(entries.collect()))
}

/// The entry whose name starts at `at`, and the end of what is read of it.
fn entry(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
    version: u32,
) -> Result<Option<(Opener, Entry, usize)>, CodecError> {
    let Some(opener) = opener(payload, at) else {
        return Ok(None);
    };
    let Some(name_end) = cadmpeg_core::mfc_string::text_range(payload, at).map(|range| range.end)
    else {
        return Ok(None);
    };
    let (zeros, form, id, message, tail) = if version >= WIDE_NAME_VERSION {
        (
            name_tail::ZEROS,
            name_tail::FORM,
            name_tail::SOURCE_ID,
            name_tail::MESSAGE,
            name_tail::LEN,
        )
    } else {
        (
            short_name_tail::ZEROS,
            short_name_tail::FORM,
            short_name_tail::SOURCE_ID,
            short_name_tail::MESSAGE,
            short_name_tail::LEN,
        )
    };
    let (Some(zeros_at), Some(form_at), Some(id_at), Some(message_at), Some(tail_at)) = (
        name_end.checked_add(zeros),
        name_end.checked_add(form),
        name_end.checked_add(id),
        name_end.checked_add(message),
        name_end.checked_add(tail),
    ) else {
        return Ok(None);
    };
    if !has(payload, zeros_at, &name_tail::ZEROS_VALUE) || !is_named(payload, form_at) {
        return Ok(None);
    }
    let Some(id) = View::u32_le_at(payload, id_at) else {
        return Ok(None);
    };
    let message = match payload.get(message_at).copied() {
        Some(ABSENT) => tail_at,
        Some(PRESENT) => match text(ctx, payload, tail_at)? {
            Some((_, end)) => end,
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    let Some(comment_at) = message.checked_add(message_tail::COMMENT) else {
        return Ok(None);
    };
    let Some((_, comment)) = text(ctx, payload, comment_at)? else {
        return Ok(None);
    };
    let Some((name, _)) = text(ctx, payload, at)? else {
        return Ok(None);
    };
    let mut entry = Entry {
        id,
        name,
        kind: Kind::Unknown,
        placed: None,
    };
    let mut end = comment;
    for start in placement_starts(payload, comment).into_iter().flatten() {
        if entry.placed.is_none() {
            if let Some((placed, after)) = placed(ctx, payload, start)? {
                entry.placed = Some(placed);
                end = after;
            }
        }
    }
    Ok(Some((opener, entry, end)))
}

/// The class tag of the entry with its name string at `at`. The tag of the name
/// object stands between them.
fn opener(payload: &[u8], at: usize) -> Option<Opener> {
    let (name, start) = tag_before(payload, at)?;
    if !name.opens(NAME_CLASS) {
        return None;
    }
    Opener::of(tag_before(payload, start)?.0)
}

/// The configuration of the document that a component's configuration name
/// gives, and whether the component is a flexible sub-assembly, which has a
/// suffix with a number of its own.
fn document_configuration(name: &str) -> (&str, bool) {
    name.rsplit_once(FLEXIBLE)
        .filter(|(_, number)| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
        .map_or((name, false), |(configuration, _)| (configuration, true))
}

/// Where the placement starts behind a comment that ends at `end`, for each
/// layout of the comment tail that the bytes have.
fn placement_starts(payload: &[u8], end: usize) -> [Option<usize>; 2] {
    let byte = |offset: usize| {
        end.checked_add(offset)
            .and_then(|at| payload.get(at))
            .copied()
    };
    let long = byte(comment_tail::MARK).is_some_and(|mark| PLACEMENT_MARKS.contains(&mark))
        && byte(comment_tail::ZERO) == Some(comment_tail::ZERO_VALUE)
        && byte(comment_tail::ONE) == Some(comment_tail::ONE_VALUE);
    let short = end
        .checked_add(short_comment_tail::MARK)
        .is_some_and(|at| has(payload, at, &short_comment_tail::MARK_VALUE))
        && byte(short_comment_tail::ONE) == Some(short_comment_tail::ONE_VALUE);
    [
        long.then(|| end.checked_add(comment_tail::LEN)).flatten(),
        short
            .then(|| end.checked_add(short_comment_tail::LEN))
            .flatten(),
    ]
}

/// The placement at `at`, the document and the configuration name behind it.
/// Without the name the placement is not the one of the layout.
fn placed(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<(Placed, usize)>, CodecError> {
    let Some((Some(transform), after)) = placement(payload, at) else {
        return Ok(None);
    };
    let box_len = if has(payload, after, &box_absent::FLAG_VALUE) {
        box_absent::LEN
    } else if has(payload, after, &stored_box::FLAG_VALUE) {
        stored_box::LEN
    } else {
        return Ok(None);
    };
    let Some(document) = after.checked_add(box_len) else {
        return Ok(None);
    };
    let Some((document, end)) = tag(payload, document) else {
        return Ok(None);
    };
    let Some(config_at) = end.checked_add(document_tail::CONFIGURATION) else {
        return Ok(None);
    };
    let Some((configuration, end)) = text(ctx, payload, config_at)? else {
        return Ok(None);
    };
    let (name, flexible) = document_configuration(&configuration);
    Ok(Some((
        Placed {
            transform,
            document: match document {
                Tag::Object(number) if number != 0 => Some(number),
                _ => None,
            },
            configuration: name.to_owned(),
            flexible,
            stamp: end
                .checked_add(configuration_tail::STAMP)
                .and_then(|at| View::u32_le_at(payload, at)),
        },
        end,
    )))
}

/// A rotation flag, the rotation of the row-vector matrix when it is set, the
/// translation in metres and the scale `1`.
fn placement(payload: &[u8], at: usize) -> Option<(Option<Transform>, usize)> {
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let (rotation, translation, scale, len) = match *payload.get(at)? {
        straight::TURNED_VALUE => (
            identity,
            straight::TRANSLATION,
            straight::SCALE,
            straight::LEN,
        ),
        turned::TURNED_VALUE => (
            View::f64s_le_at(payload, at.checked_add(turned::ROTATION)?)?,
            turned::TRANSLATION,
            turned::SCALE,
            turned::LEN,
        ),
        _ => return None,
    };
    let translation = View::f64s_le_at::<3>(payload, at.checked_add(translation)?)?;
    let [scale] = View::f64s_le_at(payload, at.checked_add(scale)?)?;
    let mut rows = [[0.0_f64; 4]; 3];
    for (i, row) in rows.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().take(3).enumerate() {
            let index = j.checked_mul(3)?.checked_add(i)?;
            *cell = *rotation.get(index)?;
        }
        row[3] = translation[i] * NATIVE_TO_IR;
    }
    let one = scale.to_bits() == 1.0_f64.to_bits();
    let placed = Transform::affine(rows)
        .filter(|_| one)
        .and_then(|transform| transform.component_placement(EPS_PLACEMENT_SIMILARITY));
    Some((placed, at.checked_add(len)?))
}
