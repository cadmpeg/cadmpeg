// SPDX-License-Identifier: Apache-2.0
//! Read the stored properties of a component from its aggregate record
//! (f3d.md §3.1, "Component property groups").

use cadmpeg_core::decode::View;

use crate::bytes::{
    lp_ascii_filtered_view, lp_utf16_bounded, skip_lp_u32_bytes, take_reference, Reference,
};
use crate::layout::component_aggregate_head as head;

/// Type versions whose head stores an LP-UTF16 text after the property block.
const TEXT_VERSIONS: std::ops::RangeInclusive<u32> = 20..=21;
/// The value after the switch byte of the head.
const SCALE: f32 = 1.0;

/// Reference slots between the head of the aggregate and its property groups.
const REFERENCE_SLOTS: usize = 8;
/// Width of the persistent-identity counter that follows the groups.
const COUNTER_LEN: usize = 8;

/// The built-in properties that a component aggregate stores.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ComponentProperties {
    pub(crate) part_number: Option<String>,
    pub(crate) description: Option<String>,
    /// The set name and the name of each property of a named property set,
    /// or of a name other than the two built-in ones.
    pub(crate) unassigned: Vec<(String, String)>,
}

/// The property groups of the aggregate of type version `version` whose record
/// is `frame`. `None` where the record does not hold the stated head, slots,
/// groups and counter, or where one built-in property occurs twice.
pub(super) fn component_properties(frame: &[u8], version: u32) -> Option<ComponentProperties> {
    let mut at = after_head(frame, version)?;
    for _ in 0..REFERENCE_SLOTS {
        match take_reference(frame, &mut at)? {
            Reference::Null | Reference::Local { .. } => {}
            Reference::CrossSegment { .. } | Reference::CrossDocument { .. } => return None,
        }
    }
    let mut out = ComponentProperties::default();
    for _ in 0..take_count(frame, &mut at)? {
        let set = take_text(frame, &mut at)?;
        for _ in 0..take_count(frame, &mut at)? {
            let name = take_text(frame, &mut at)?;
            let value = take_text(frame, &mut at)?;
            let field = match (set.as_str(), name.as_str()) {
                ("", "Part Number") => &mut out.part_number,
                ("", "Description") => &mut out.description,
                _ => {
                    out.unassigned.push((set.clone(), name));
                    continue;
                }
            };
            if field.replace(value).is_some() {
                return None;
            }
        }
    }
    (frame.len().checked_sub(at)? >= COUNTER_LEN).then_some(out)
}

/// The offset of the first reference slot.
fn after_head(frame: &[u8], version: u32) -> Option<usize> {
    if frame.get(head::ZERO..head::ZERO + head::ZERO_VALUE.len()) != Some(&head::ZERO_VALUE[..]) {
        return None;
    }
    let mut at = head::LEN;
    if take_flag(frame.get(head::PROPERTY_BLOCK))? {
        for _ in 0..take_count(frame, &mut at)? {
            skip_block_property(frame, &mut at)?;
        }
    }
    if TEXT_VERSIONS.contains(&version) {
        take_text(frame, &mut at)?;
    }
    take_flag(frame.get(at))?;
    at += 1;
    (View::f32_le_at(frame, at)? == SCALE).then_some(at + 4)
}

/// Move past one property of the property block.
pub(super) fn skip_block_property(frame: &[u8], at: &mut usize) -> Option<()> {
    let (_, after_name) = lp_ascii_filtered_view(frame, *at, 0..=256, u8::is_ascii_graphic)?;
    let (kind, value) = lp_ascii_filtered_view(frame, after_name, 1..=256, u8::is_ascii_graphic)?;
    *at = value;
    match kind {
        "IntrinsicMetaTypebool" => {
            take_flag(frame.get(value))?;
            *at += 1;
        }
        "IntrinsicMetaTypeuint64" | "IntrinsicMetaTypedouble" => *at += 8,
        "IntrinsicMetaTypeHString" => skip_lp_u32_bytes(frame, at)?,
        "IntrinsicMetaTypeIString" => {
            take_text(frame, at)?;
        }
        "StrongRefMetaType" => {
            take_reference(frame, at)?;
        }
        _ => return None,
    }
    Some(())
}

fn take_flag(byte: Option<&u8>) -> Option<bool> {
    match byte? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn take_count(frame: &[u8], at: &mut usize) -> Option<u32> {
    let count = View::u32_le_at(frame, *at)?;
    *at += 4;
    Some(count)
}

fn take_text(frame: &[u8], at: &mut usize) -> Option<String> {
    let (text, end) = lp_utf16_bounded(frame, *at, 0..=frame.len() / 2)?;
    *at = end;
    Some(text)
}

#[cfg(test)]
mod tests;
