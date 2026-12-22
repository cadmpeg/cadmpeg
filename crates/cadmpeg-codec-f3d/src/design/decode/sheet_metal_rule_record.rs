// SPDX-License-Identifier: Apache-2.0
//! Read the values of a sheet-metal rule record.

use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::layout::sheet_metal_bend_allowance as allowance_layout;
use crate::layout::sheet_metal_rule_prefix as rule_layout;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use std::collections::HashMap;

/// The linear bend-allowance record that a version-1 rule names.
const ALLOWANCE_GUID: &str = "B4439D38-AFFE-464E-A4CB-CD6620BEBB78";

/// The values of one rule record, lengths in centimetres.
#[derive(Clone)]
pub(super) struct RuleValues {
    pub(super) bend_radius: Option<Located<PositiveReal>>,
    pub(super) thickness: Option<Located<PositiveReal>>,
    pub(super) k_factor: Option<Located<FiniteReal>>,
    /// Whether the places of the bend radius and the K factor are taken from
    /// the version-1 form.
    pub(super) assumed: bool,
}

/// Read a rule record of `version` whose primary frame is `view`.
/// `frame` gives the primary frame of a record of the same stream.
pub(super) fn read<'a>(
    mut view: View<'a>,
    version: u32,
    types: &HashMap<u64, (&str, u32)>,
    frame: impl Fn(u32) -> Option<View<'a>>,
) -> Option<RuleValues> {
    if !matches!(version, 0 | 1) {
        return None;
    }
    view.skip(rule_layout::ZERO_RUN_11)?;
    zeros(
        &mut view,
        rule_layout::ENTRY_WORD - rule_layout::ZERO_RUN_11,
    )?;
    if version == 0 {
        let count = view.u32_le()?;
        let count = view.counted(u64::from(count), 11)?;
        for _ in 0..count.get() {
            reference(&mut view)?;
        }
    }
    view.skip(rule_layout::FIRST_ENTRY_NAME - rule_layout::ENTRY_WORD)?;
    entry(&mut view)?;
    let mut second = view;
    let bend_radius = entry(&mut second).and_then(|(_, value)| positive(value));
    let trailer = trailer(view)?;
    let k_factor = match (&trailer, version) {
        (Some(trailer), 0) => trailer.scalar,
        (Some(trailer), _) => allowance(trailer.rest, types, frame),
        (None, _) => None,
    };
    Some(RuleValues {
        bend_radius,
        thickness: trailer.map(|trailer| trailer.thickness),
        k_factor,
        assumed: version == 0,
    })
}

fn zeros(view: &mut View<'_>, count: usize) -> Option<()> {
    view.take(count)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())
}

fn positive(value: Located<f64>) -> Option<Located<PositiveReal>> {
    Some(Located {
        value: PositiveReal::new(value.value)?,
        offset: value.offset,
    })
}

/// An LP-UTF16 expression and its f64 value.
fn entry(view: &mut View<'_>) -> Option<(String, Located<f64>)> {
    let (name, width) = lp_utf16_bounded(view.unread(), 0, 1..=64)?;
    let mut after = *view;
    after.skip(width)?;
    let value = Located {
        offset: u64_from_index(after.position()),
        value: after.f64_le()?,
    };
    *view = after;
    Some((name, value))
}

fn reference(view: &mut View<'_>) -> Option<u32> {
    let mut width = 0;
    let (target, _) = take_reference(view.unread(), &mut width)?.local()?;
    let target = u32::try_from(target).ok()?;
    view.skip(width)?;
    Some(target)
}

struct Trailer<'a> {
    /// The finite f64 before the material name.
    scalar: Option<Located<FiniteReal>>,
    thickness: Located<PositiveReal>,
    /// The bytes after the thickness value.
    rest: View<'a>,
}

/// The one material name that a `Thickness` entry follows. `None` refuses a
/// record with two of them; `Some(None)` is a record with none.
fn trailer(view: View<'_>) -> Option<Option<Trailer<'_>>> {
    let mut found = None;
    let mut at = view;
    while !at.is_empty() {
        if let Some(trailer) = trailer_at(view, at) {
            if found.replace(trailer).is_some() {
                return None;
            }
        }
        at.skip(1)?;
    }
    Some(found)
}

fn trailer_at<'a>(record: View<'a>, at: View<'a>) -> Option<Trailer<'a>> {
    let (_, width) = lp_utf16_bounded(at.unread(), 0, 1..=128)?;
    let mut rest = at;
    rest.skip(width)?;
    let (name, thickness) = entry(&mut rest)?;
    if name != "Thickness" {
        return None;
    }
    let scalar = at.position().checked_sub(8).and_then(|start| {
        let mut scalar = record;
        scalar.seek(start)?;
        Some(Located {
            offset: u64_from_index(start),
            value: FiniteReal::new(scalar.f64_le()?)?,
        })
    });
    Some(Trailer {
        scalar,
        thickness: positive(thickness)?,
        rest,
    })
}

/// The K factor of the allowance record that a version-1 rule names after its
/// thickness expression.
fn allowance<'a>(
    mut rest: View<'a>,
    types: &HashMap<u64, (&str, u32)>,
    frame: impl Fn(u32) -> Option<View<'a>>,
) -> Option<Located<FiniteReal>> {
    entry(&mut rest)?;
    reference(&mut rest)?;
    let target = reference(&mut rest)?;
    let (guid, version) = types.get(&u64::from(target))?;
    if !guid.eq_ignore_ascii_case(ALLOWANCE_GUID) || *version != 0 {
        return None;
    }
    let mut view = frame(target)?;
    view.skip(allowance_layout::ZERO_RUN)?;
    zeros(
        &mut view,
        allowance_layout::K_FACTOR - allowance_layout::ZERO_RUN,
    )?;
    Some(Located {
        offset: u64_from_index(view.position()),
        value: FiniteReal::new(view.f64_le()?)?,
    })
}

#[cfg(test)]
mod tests;
