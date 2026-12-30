// SPDX-License-Identifier: Apache-2.0
//! Read the stored properties of a component from its aggregate record
//! (f3d.md §3.1, "Component property groups").
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::layout::component_aggregate_head as head;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, Reference};

const TEXT_VERSIONS: std::ops::RangeInclusive<u32> = 20..=21;
const SCALE: f32 = 1.0;

const REFERENCE_SLOTS: usize = 8;
const COUNTER_LEN: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ComponentProperties {
    pub(crate) part_number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) unassigned: Vec<(String, String)>,
}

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

fn after_head(frame: &[u8], version: u32) -> Option<usize> {
    let zero_end = head::ZERO.checked_add(head::ZERO_VALUE.len())?;
    if frame.get(head::ZERO..zero_end) != Some(&head::ZERO_VALUE[..]) {
        return None;
    }
    let mut at = PropertyBlock::read(frame, head::PROPERTY_BLOCK)?.end();
    if TEXT_VERSIONS.contains(&version) {
        take_text(frame, &mut at)?;
    }
    take_flag(frame.get(at))?;
    at = at.checked_add(1)?;
    if View::f32_le_at(frame, at)? == SCALE {
        at.checked_add(4)
    } else {
        None
    }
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
    *at = at.checked_add(4)?;
    Some(count)
}

fn take_text(frame: &[u8], at: &mut usize) -> Option<String> {
    let (text, end) = lp_utf16_bounded(frame, *at, 0..=frame.len().checked_div(2)?)?;
    *at = end;
    Some(text)
}

#[cfg(test)]
mod tests;
