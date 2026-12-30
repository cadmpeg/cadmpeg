// SPDX-License-Identifier: Apache-2.0
//! Assembly component table: the `members` record of `NeuAsmSld`
//! ([spec §9](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#9-assembly-component-table)).
//!
//! [`member_table`] reads one table from a section payload. Rows decode in
//! source order; the first row the grammar does not admit ends the table and
//! is recorded as its stop.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod features;

use cadmpeg_core::decode::View;

use features::ComponentFeatures;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Components {
    Table(MemberTable),
    Features(ComponentFeatures),
}

impl Components {
    pub(crate) fn members(&self) -> &[Member] {
        match self {
            Self::Table(table) => &table.members,
            Self::Features(features) => &features.members,
        }
    }

    pub(crate) fn table(&self) -> Option<&MemberTable> {
        match self {
            Self::Table(table) => Some(table),
            Self::Features(_) => None,
        }
    }
}

const MEMBERS_FIELD: &[u8] = b"\xe0\x00members\0";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MemberTable {
    pub(crate) offset: usize,
    pub(crate) declared: u32,
    pub(crate) members: Vec<Member>,
    pub(crate) stop: Option<MemberTableStop>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemberTableStop {
    pub(crate) offset: usize,
    pub(crate) reason: &'static str,
    pub(crate) row: Option<RowFault>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowFault {
    /// The bytes break the row grammar: a fixed token differs, a field runs
    /// past the section, a repeat token opens a run, or a name is not UTF-8.
    Broken,
    Unread,
}

use crate::psb::{complete_compact, expect, raw_array_header, RawArrayHeader};
use crate::scalar;
use RowFault::{Broken, Unread};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Member {
    pub(crate) offset: usize,
    pub(crate) id: u32,
    pub(crate) kind: MemberKind,
    pub(crate) name: String,
    pub(crate) family_name: String,
    pub(crate) frame: Option<[f64; 12]>,
    pub(crate) suppressed: Option<bool>,
    pub(crate) config_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemberKind {
    Assembly,
    Part,
    Other(u8),
}

impl MemberKind {
    fn from_byte(byte: u8) -> Self {
        match byte {
            1 => Self::Assembly,
            2 => Self::Part,
            other => Self::Other(other),
        }
    }

    pub(crate) fn extension(self) -> Option<&'static str> {
        match self {
            Self::Assembly => Some("asm"),
            Self::Part => Some("prt"),
            Self::Other(_) => None,
        }
    }
}

impl MemberTable {
    pub(crate) fn at(mut self, base: usize) -> Option<Self> {
        self.offset = self.offset.checked_add(base)?;
        for member in &mut self.members {
            member.offset = member.offset.checked_add(base)?;
        }
        if let Some(stop) = &mut self.stop {
            stop.offset = stop.offset.checked_add(base)?;
        }
        Some(self)
    }
}

const COMPONENT_ATTRIBUTE_REF_TYPE: u32 = 0x027b;

fn config_names(payload: &[u8]) -> std::collections::BTreeMap<u32, String> {
    use cadmpeg_core::bytes::find_from;
    const MARKER: &[u8] = b"\xe3ConfigName\0\xe2\x33";
    let mut names = std::collections::BTreeMap::new();
    let mut from = 0_usize;
    while let Some(at) = find_from(payload, MARKER, from) {
        let Some(start) = at.checked_add(MARKER.len()) else {
            break;
        };
        let Some(length) = payload
            .get(start..)
            .and_then(|rest| rest.iter().position(|&byte| byte == 0))
        else {
            break;
        };
        let Some(value_end) = start.checked_add(length) else {
            break;
        };
        let Some(value) = payload.get(start..value_end) else {
            break;
        };
        let Some(after) = value_end.checked_add(1) else {
            break;
        };
        let Some(next_from) = at.checked_add(1) else {
            break;
        };
        let Some((id, after_id)) = crate::psb::compact_int(payload, after) else {
            from = next_from;
            continue;
        };
        let Some((ref_type, end)) = crate::psb::compact_int(payload, after_id) else {
            from = after_id.max(next_from);
            continue;
        };
        if ref_type == COMPONENT_ATTRIBUTE_REF_TYPE {
            if let Ok(text) = std::str::from_utf8(value) {
                if !text.is_empty() && !text.chars().any(char::is_control) {
                    names.insert(id, text.to_owned());
                }
            }
        }
        from = end.max(next_from);
    }
    names
}

pub(crate) fn member_table(payload: &[u8]) -> Option<MemberTable> {
    let start = crate::psb::exactly_one_match(payload, MEMBERS_FIELD)?;
    let mut view = View::over_retained(payload);
    view.seek(start.checked_add(MEMBERS_FIELD.len())?)?;
    expect(&mut view, &[0xf1])?;
    let RawArrayHeader {
        count: declared,
        class: element,
        ..
    } = raw_array_header(&mut view, complete_compact, complete_compact)?;
    expect(&mut view, &[0xe3])?;
    let configs = config_names(payload);
    let mut table = MemberTable {
        offset: start,
        declared,
        members: Vec::new(),
        stop: None,
    };
    if declared == 0 {
        return Some(table);
    }
    let mut row_start = view.position();
    let mut terminator = match schema_row(&mut view, element) {
        Ok((member, terminator)) => {
            let mut member = Member {
                offset: row_start,
                ..member
            };
            member.config_name = configs.get(&member.id).cloned();
            table.members.push(member);
            terminator
        }
        Err(fault) => {
            table.stop = Some(MemberTableStop {
                offset: row_start,
                reason: match fault {
                    Broken => "the named first row does not match the component row grammar",
                    Unread => {
                        "the named first row holds a value form the row grammar does not read"
                    }
                },
                row: Some(fault),
            });
            return Some(table);
        }
    };
    while terminator == ROW_CONTINUES {
        row_start = view.position();
        match positional_row(&mut view, element) {
            Ok((member, next)) => {
                let mut member = Member {
                    offset: row_start,
                    ..member
                };
                member.config_name = configs.get(&member.id).cloned();
                table.members.push(member);
                terminator = next;
            }
            Err(fault) => {
                table.stop = Some(MemberTableStop {
                    offset: row_start,
                    reason: match fault {
                        Broken => "a positional row does not match the component row grammar",
                        Unread => {
                            "a positional row holds a value form the row grammar does not read"
                        }
                    },
                    row: Some(fault),
                });
                return Some(table);
            }
        }
    }
    if u32::try_from(table.members.len()).ok() != Some(declared) {
        table.stop = Some(MemberTableStop {
            offset: view.position(),
            reason: "the table ends with a row count that differs from its declared count",
            row: None,
        });
    }
    Some(table)
}

const ROW_CONTINUES: u8 = 0xe3;
const TABLE_ENDS: u8 = 0xf4;

pub(crate) fn member_fields(payload: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let mut next = cadmpeg_core::bytes::find(payload, MEMBERS_FIELD);
    std::iter::from_fn(move || {
        let at = next?;
        next = at
            .checked_add(1)
            .and_then(|from| cadmpeg_core::bytes::find_from(payload, MEMBERS_FIELD, from));
        Some(at)
    })
}

fn token(view: &mut View<'_>, bytes: &[u8]) -> Result<(), RowFault> {
    expect(view, bytes).ok_or(Broken)
}

/// A NUL-terminated UTF-8 model name. A name without its NUL in the section,
/// or that is not UTF-8, breaks the grammar; an empty name or one with a
/// control character has no reading here.
fn name(view: &mut View<'_>) -> Result<String, RowFault> {
    let length = view
        .unread()
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(Broken)?;
    let bytes = view.take(length).ok_or(Broken)?;
    view.skip(1).ok_or(Broken)?;
    let text = std::str::from_utf8(bytes).map_err(|_| Broken)?;
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err(Unread);
    }
    Ok(text.to_owned())
}

fn terminator(view: &mut View<'_>) -> Result<u8, RowFault> {
    let byte = view.u8().ok_or(Broken)?;
    matches!(byte, ROW_CONTINUES | TABLE_ENDS)
        .then_some(byte)
        .ok_or(Broken)
}

fn named(view: &mut View<'_>, kind: u8, field: &[u8]) -> Result<(), RowFault> {
    token(view, &[0xe0, kind])?;
    token(view, field)?;
    token(view, &[0])
}

fn optional_named(view: &mut View<'_>, kind: u8, field: &[u8]) -> Result<bool, RowFault> {
    let unread = view.unread();
    let field_end = 2_usize.checked_add(field.len()).ok_or(Broken)?;
    let len = field_end.checked_add(1).ok_or(Broken)?;
    let matches = unread.len() >= len
        && unread.first() == Some(&0xe0)
        && unread.get(1) == Some(&kind)
        && unread.get(2..field_end) == Some(field)
        && unread.get(field_end) == Some(&0);
    if matches {
        view.skip(len).ok_or(Broken)?;
    }
    Ok(matches)
}

fn element_repeat(view: &mut View<'_>, element: u32) -> Result<(), RowFault> {
    if view.unread().starts_with(&[0xf1, 0xf7]) {
        view.skip(2).ok_or(Broken)?;
        if complete_compact(view).ok_or(Broken)? != element {
            return Err(Broken);
        }
    }
    Ok(())
}

fn null_reference(view: &mut View<'_>) -> Result<(), RowFault> {
    match view.u8() {
        Some(NULL_REFERENCE) => Ok(()),
        Some(_) => Err(Unread),
        None => Err(Broken),
    }
}

fn schema_row(view: &mut View<'_>, element: u32) -> Result<(Member, u8), RowFault> {
    named(view, 0x01, b"id")?;
    let id = complete_compact(view).ok_or(Broken)?;
    named(view, 0x01, b"type")?;
    let kind = MemberKind::from_byte(view.u8().ok_or(Broken)?);
    named(view, 0x0a, b"name")?;
    let child = name(view)?;
    named(view, 0x0a, b"family_name")?;
    let family_name = name(view)?;
    if optional_named(view, 0x00, b"tha_ref")? {
        null_reference(view)?;
    }
    let mut frame = [0.0; 12];
    for (field, slots) in [&b"e1"[..], b"e2", b"e3", b"origin"]
        .into_iter()
        .zip(frame.chunks_exact_mut(3))
    {
        named(view, 0x02, field)?;
        token(view, &[0xf8, 0x03])?;
        frame_slots(view, slots)?;
    }
    element_repeat(view, element)?;
    let terminator = terminator(view)?;
    Ok((
        Member {
            offset: 0,
            id,
            kind,
            name: child,
            family_name,
            frame: Some(frame),
            suppressed: None,
            config_name: None,
        },
        terminator,
    ))
}

fn positional_row(view: &mut View<'_>, element: u32) -> Result<(Member, u8), RowFault> {
    let id = complete_compact(view).ok_or(Broken)?;
    let kind = MemberKind::from_byte(view.u8().ok_or(Broken)?);
    let child = name(view)?;
    let family_name = name(view)?;
    if view.unread().first() == Some(&NULL_REFERENCE) {
        view.skip(1).ok_or(Broken)?;
    }
    let mut frame = [0.0; 12];
    frame_slots(view, &mut frame)?;
    element_repeat(view, element)?;
    let terminator = terminator(view)?;
    Ok((
        Member {
            offset: 0,
            id,
            kind,
            name: child,
            family_name,
            frame: Some(frame),
            suppressed: None,
            config_name: None,
        },
        terminator,
    ))
}

const NULL_REFERENCE: u8 = 0xe1;

/// Fill `slots` from consecutive member-frame scalar tokens.
///
/// `e4`, `e5`, and `e6` repeat the preceding slot of the same run one, two,
/// or three times. A token of a form the slot table does not state has no
/// reading here; a stated token that runs past the section, decodes to a
/// non-finite value, or repeats at the start of a run breaks the grammar.
fn frame_slots(view: &mut View<'_>, slots: &mut [f64]) -> Result<(), RowFault> {
    let mut filled = 0_usize;
    while filled < slots.len() {
        let head = view.u8().ok_or(Broken)?;
        if let 0xe4..=0xe6 = head {
            let previous = *slots
                .get(filled.checked_sub(1).ok_or(Broken)?)
                .ok_or(Broken)?;
            let at = view.read_len().checked_sub(1).ok_or(Broken)?;
            let (count, _) =
                crate::psb::repeat_run(view.window(), at, |_, _| None).ok_or(Broken)?;
            let end = filled.checked_add(count).ok_or(Broken)?;
            slots.get_mut(filled..end).ok_or(Broken)?.fill(previous);
            filled = end;
            continue;
        }
        if !stated_slot(head, view.unread()) {
            return Err(Unread);
        }
        *slots.get_mut(filled).ok_or(Broken)? = scalar::frame_scalar(head, view).ok_or(Broken)?;
        filled = filled.checked_add(1).ok_or(Broken)?;
    }
    Ok(())
}

fn stated_slot(head: u8, rest: &[u8]) -> bool {
    match head {
        0x00..=0x02 => rest
            .first()
            .is_none_or(|selector| scalar::constant_bits(*selector).is_some()),
        0x19..=0x4a => true,
        0xee => rest.get(2).is_none_or(|byte| *byte == 0xff),
        0x04 | 0x0f | 0x10 | 0x18 | 0x4b..=0xdf | 0xea | 0xeb | 0xec | 0xed => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
