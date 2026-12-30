// SPDX-License-Identifier: Apache-2.0
//! Scene objects of the `Shape Contents` stream (`ironcad.md` §6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::View;

use crate::layout::{shape_object_header as header, shape_object_item as item};
use crate::placement::{marked_text, NAME_MARKER};

pub(crate) const BODY_ITEM: u16 = 20;

pub(crate) const MEMBER_ITEM: u16 = 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SceneObject {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) end: u64,
    pub(crate) kind: ObjectKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectKind {
    Body,
    Assembly,
    Other,
}

pub(crate) fn objects(payload: &[u8]) -> Vec<SceneObject> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = find_from(payload, &NAME_MARKER, at) {
        let Some(next_at) = found.checked_add(NAME_MARKER.len()) else {
            break;
        };
        at = next_at;
        if let Some(object) = object_at(payload, found) {
            out.push(object);
        }
    }
    out
}

fn object_at(payload: &[u8], name: usize) -> Option<SceneObject> {
    let start = name.checked_sub(header::LEN)?;
    if View::u32_le_at(payload, start.checked_add(header::RESERVED)?)? != 0 {
        return None;
    }
    let (text, after) = marked_text(payload, name).filter(|(text, _)| !text.is_empty())?;
    if View::u32_le_at(payload, after)? != 0 {
        return None;
    }
    let end = View::u64_le_at(payload, start.checked_add(header::END)?)?;
    let kinds = item_kinds(payload, after.checked_add(4)?)?;
    let kind = if kinds.contains(&BODY_ITEM) {
        ObjectKind::Body
    } else if kinds.contains(&MEMBER_ITEM) {
        ObjectKind::Assembly
    } else {
        ObjectKind::Other
    };
    Some(SceneObject {
        id: View::u32_le_at(payload, start.checked_add(header::ID)?)?,
        name: text,
        end,
        kind,
    })
}

fn item_kinds(payload: &[u8], mut at: usize) -> Option<Vec<u16>> {
    let mut kinds = Vec::new();
    loop {
        let next = at.checked_add(item::LEN)?;
        payload.get(at..next)?;
        if View::u32_le_at(payload, at.checked_add(item::TAG)?)? != item::TAG_VALUE {
            return None;
        }
        if View::u64_le_at(payload, at.checked_add(item::HANDLE)?)? == u64::MAX {
            return Some(kinds);
        }
        if View::u16_le_at(payload, at.checked_add(item::COUNT)?)? != item::COUNT_VALUE {
            return None;
        }
        kinds.push(View::u16_le_at(payload, at.checked_add(item::KIND)?)?);
        at = next;
    }
}

#[cfg(test)]
mod tests;
