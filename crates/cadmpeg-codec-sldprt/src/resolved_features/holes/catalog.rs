// SPDX-License-Identifier: Apache-2.0
//! Catalogue designations in Hole Wizard data.

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::StandardSize;

fn text(bytes: &mut &[u8]) -> Option<String> {
    let tail = bytes.strip_prefix(&[0xff, 0xfe, 0xff])?;
    let (&length, mut tail) = tail.split_first()?;
    let length = if length == 0xff {
        let length = usize::from(View::u16_le_at(tail, 0)?);
        tail = tail.get(2..)?;
        length
    } else {
        usize::from(length)
    };
    let end = length.checked_mul(2)?;
    let units = tail.get(..end)?;
    let value = std::char::decode_utf16(super::super::names::utf16_units(units))
        .collect::<Result<String, _>>()
        .ok()?;
    *bytes = tail.get(end..)?;
    Some(value)
}

fn designation(mut bytes: &[u8]) -> Option<StandardSize> {
    let diameter = text(&mut bytes)?;
    let depth = text(&mut bytes)?;
    if !matches!(diameter.as_str(), "Hole Dia." | "Thru Hole Dia.")
        || !matches!(depth.as_str(), "Hole Depth" | "Thru Hole Depth")
    {
        return None;
    }
    for expected in [200, 1, 0] {
        if View::u32_le_at(bytes, 0)? != expected {
            return None;
        }
        bytes = bytes.get(4..)?;
    }
    let standard = NonBlankString::new(text(&mut bytes)?)?;
    let kind = NonBlankString::new(text(&mut bytes)?);
    let size = NonBlankString::new(text(&mut bytes)?).map(Dimension::Literal);
    Some(StandardSize {
        standard,
        kind,
        size,
        class: None,
    })
}

pub(crate) fn read(bytes: &[u8]) -> Option<StandardSize> {
    let mut found = None;
    for (offset, _) in bytes
        .windows(3)
        .enumerate()
        .filter(|(_, tag)| *tag == [0xff, 0xfe, 0xff])
    {
        let Some(value) = designation(&bytes[offset..]) else {
            continue;
        };
        if found.as_ref().is_some_and(|previous| previous != &value) {
            return None;
        }
        found = Some(value);
    }
    found
}

#[cfg(test)]
mod tests;
