// SPDX-License-Identifier: Apache-2.0
//! Read the values of a sheet-metal rule record.

use super::scopes::shared_frames::zeros;
use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::layout::sheet_metal_bend_allowance as allowance_layout;
use crate::layout::sheet_metal_rule_prefix as rule_layout;
use crate::records::identity::Located;
use crate::records::sheet_metal_settings::SETTINGS_GUID;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveReal};

/// The linear bend-allowance record that a version-1 rule names.
const ALLOWANCE_GUID: &str = "B4439D38-AFFE-464E-A4CB-CD6620BEBB78";
/// The number of UUIDs after the fifth entry of a version-1 rule.
const UUIDS: usize = 5;
const UUID_LEN: usize = 36;

/// The values of one rule record, lengths in centimetres.
#[derive(Clone)]
pub(super) struct RuleValues {
    /// The inside bend radius. A radius of 0 is a sharp bend.
    pub(super) bend_radius: Option<Located<NonNegativeReal>>,
    pub(super) thickness: Option<Located<PositiveReal>>,
    /// The parameter record that holds the thickness.
    pub(super) thickness_parameter: u32,
    pub(super) k_factor: Option<Located<FiniteReal>>,
    /// Whether the places of the bend radius and the K factor are taken from
    /// the version-1 form.
    pub(super) assumed: bool,
    /// The display name of the rule.
    pub(super) name: Option<String>,
}

/// Read a rule record of `version` whose primary frame is `view`.
/// `frame` gives the primary frame of a record of the same stream.
pub(super) fn read<'a>(
    mut view: View<'a>,
    version: u32,
    types: &crate::design::decode::meta::StreamTypes<'_>,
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
        settings_references(&mut view, types)?;
    }
    view.u32_le()?;
    entry(&mut view)?;
    if version == 0 && !matches!(view.u8()?, 0 | 1) {
        return None;
    }
    let bend_radius = nonnegative(entry(&mut view)?);
    entry(&mut view)?;
    entry(&mut view)?;
    view.u32_le()?;
    entry(&mut view)?;
    if version == 1 {
        for _ in 0..UUIDS {
            uuid(&mut view)?;
        }
    }
    view.u32_le()?;
    view.u32_le()?;
    entry(&mut view)?;
    let (thickness, thickness_parameter, k_factor, name) = if version == 0 {
        text(&mut view)?;
        let k_factor = Located {
            offset: u64_from_index(view.position()),
            value: view.f64_le()?,
        };
        text(&mut view)?;
        entry(&mut view)?;
        let name = text(&mut view)?;
        let thickness = entry(&mut view)?;
        let parameter = reference(&mut view)?;
        (thickness, parameter, finite(k_factor), Some(name))
    } else {
        text(&mut view)?;
        if let Some((thickness, parameter, name)) = inline_factor_tail(view, types) {
            (thickness, parameter, None, Some(name))
        } else {
            text(&mut view)?;
            entry(&mut view)?;
            let thickness = entry(&mut view)?;
            let parameter = reference(&mut view)?;
            let target = reference(&mut view)?;
            let name = closing(view, types).map(|(_, name)| name);
            (thickness, parameter, allowance(target, types, frame), name)
        }
    };
    Some(RuleValues {
        bend_radius,
        thickness: positive(thickness),
        thickness_parameter,
        k_factor,
        assumed: version == 0,
        name,
    })
}

/// The thickness, its parameter and the name of a version-1 rule that stores
/// an f64 before its material name and its settings references at its end.
/// `view` starts at that f64.
fn inline_factor_tail(
    mut view: View<'_>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(Located<f64>, u32, String)> {
    view.f64_le()?;
    text(&mut view)?;
    entry(&mut view)?;
    let thickness = entry(&mut view)?;
    let parameter = reference(&mut view)?;
    let (flag, name) = closing(view, types)?;
    (flag == 1).then_some((thickness, parameter, name))
}

/// The byte `0` or `1` and the display name of a version-1 rule, whose record
/// closes with the settings records that name it. `view` starts at the unit.
fn closing(
    mut view: View<'_>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(u8, String)> {
    text(&mut view)?;
    let flag = view.u8()?;
    text(&mut view)?;
    let name = text(&mut view)?;
    settings_references(&mut view, types)?;
    (flag <= 1 && view.remaining() == 0).then_some((flag, name))
}

/// A u32 count and that many references to settings records.
fn settings_references(
    view: &mut View<'_>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<()> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), 11)?;
    for _ in 0..count.get() {
        settings_reference(view, types)?;
    }
    Some(())
}

fn positive(value: Located<f64>) -> Option<Located<PositiveReal>> {
    Some(Located {
        value: PositiveReal::new(value.value)?,
        offset: value.offset,
    })
}

fn nonnegative(value: Located<f64>) -> Option<Located<NonNegativeReal>> {
    Some(Located {
        value: NonNegativeReal::new(value.value)?,
        offset: value.offset,
    })
}

fn finite(value: Located<f64>) -> Option<Located<FiniteReal>> {
    Some(Located {
        value: FiniteReal::new(value.value)?,
        offset: value.offset,
    })
}

/// The f64 value after an LP-UTF16 expression.
fn entry(view: &mut View<'_>) -> Option<Located<f64>> {
    text(view)?;
    Some(Located {
        offset: u64_from_index(view.position()),
        value: view.f64_le()?,
    })
}

fn reference(view: &mut View<'_>) -> Option<u32> {
    typed_reference(view).map(|(target, _)| target)
}

/// A local reference and the type GUID that it carries inline.
fn typed_reference<'a>(view: &mut View<'a>) -> Option<(u32, Option<&'a str>)> {
    let mut width = 0;
    let (target, inline) = take_reference(view.unread(), &mut width)?.into_local()?;
    let target = u32::try_from(target).ok()?;
    view.skip(width)?;
    Some((target, inline))
}

/// A reference of a settings run. A type that the reference
/// carries, or that is registered for its target, is the settings type.
fn settings_reference(
    view: &mut View<'_>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<()> {
    let (target, inline) = typed_reference(view)?;
    let registered = types.get(&u64::from(target)).map(|(guid, _)| *guid);
    let mut guids = inline.into_iter().chain(registered);
    guids
        .all(|guid| guid.eq_ignore_ascii_case(SETTINGS_GUID))
        .then_some(())
}

/// An LP-UTF16 string, which can be empty.
fn text(view: &mut View<'_>) -> Option<String> {
    let unread = view.unread();
    let (text, width) = lp_utf16_bounded(unread, 0, 0..=unread.len() / 2)?;
    view.skip(width)?;
    Some(text)
}

/// An LP-ASCII UUID.
fn uuid(view: &mut View<'_>) -> Option<()> {
    if usize::try_from(view.u32_le()?).ok()? != UUID_LEN {
        return None;
    }
    let is_uuid = |byte: &u8| byte.is_ascii_hexdigit() || *byte == b'-';
    view.take(UUID_LEN)?.iter().all(is_uuid).then_some(())
}

/// The K factor of the allowance record `target` that a version-1 rule names.
fn allowance<'a>(
    target: u32,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    frame: impl Fn(u32) -> Option<View<'a>>,
) -> Option<Located<FiniteReal>> {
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
