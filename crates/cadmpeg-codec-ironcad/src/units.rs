// SPDX-License-Identifier: Apache-2.0
//! Scene units of the `Document Data` stream (`ironcad.md` §4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{utf16le_lossy, View};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};

use crate::placement::NAME_MARKER;

const UNIT_NAMES: [(&str, Quantity, UnitSymbol); 10] = [
    ("Millimeters", Quantity::Length, UnitSymbol::Mm),
    ("Centimeters", Quantity::Length, UnitSymbol::Cm),
    ("Meters", Quantity::Length, UnitSymbol::M),
    ("Inches", Quantity::Length, UnitSymbol::In),
    ("Feet", Quantity::Length, UnitSymbol::Ft),
    ("Degrees", Quantity::Angle, UnitSymbol::Deg),
    ("Radians", Quantity::Angle, UnitSymbol::Rad),
    ("Kilograms", Quantity::Mass, UnitSymbol::Kg),
    ("Grams", Quantity::Mass, UnitSymbol::G),
    ("Pounds", Quantity::Mass, UnitSymbol::Lb),
];

const UNIT_SCALES: [(f64, Quantity, UnitSymbol); 10] = [
    (0.001, Quantity::Length, UnitSymbol::Mm),
    (0.01, Quantity::Length, UnitSymbol::Cm),
    (1.0, Quantity::Length, UnitSymbol::M),
    (0.0254, Quantity::Length, UnitSymbol::In),
    (0.3048, Quantity::Length, UnitSymbol::Ft),
    (
        std::f64::consts::PI / 180.0,
        Quantity::Angle,
        UnitSymbol::Deg,
    ),
    (1.0, Quantity::Angle, UnitSymbol::Rad),
    (1.0, Quantity::Mass, UnitSymbol::Kg),
    (0.001, Quantity::Mass, UnitSymbol::G),
    (0.453_592_37, Quantity::Mass, UnitSymbol::Lb),
];

// Legacy IronCAD writes 7-digit conversion factors such as 0.453592432 kg/lb
// (~1.37e-7 relative to exact 0.45359237 kg/lb).
const EPS_SCALE_RELATIVE: f64 = 1.0e-6;

const ENTRY_STRINGS: usize = 3;

const SCENE_ENTRIES: [(usize, Quantity); 3] = [
    (0, Quantity::Length),
    (1, Quantity::Angle),
    (3, Quantity::Mass),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Quantity {
    Length,
    Angle,
    Mass,
}

impl Quantity {
    const fn label(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::Angle => "angle",
            Self::Mass => "mass",
        }
    }
}

#[derive(Debug, PartialEq)]
struct Entry {
    scale: Option<f64>,
    name: String,
}

#[derive(Debug, Default)]
pub(crate) struct SceneUnits {
    pub(crate) units: Option<UnitSystem>,
    pub(crate) unrecognized: Vec<String>,
    pub(crate) conflicts: Vec<String>,
}

const LEGACY_VERSION_CM: u32 = 0x11;
const LEGACY_VERSION_M: u32 = 0x14;
const LEGACY_HEADER_LEN: usize = 48;
const LEGACY_ENTRY_COUNT: usize = 4;
const CM_PER_M: f64 = 100.0;

pub(crate) fn scene_units(payload: &[u8]) -> SceneUnits {
    let modern = entries(payload);
    let (entries, length_in_cm) = if !modern.is_empty() {
        (modern, false)
    } else if let Some((version, legacy)) = legacy_entries(payload) {
        (legacy, version == LEGACY_VERSION_CM)
    } else {
        (Vec::new(), false)
    };
    let mut scene = SceneUnits::default();
    if entries.is_empty() {
        scene
            .unrecognized
            .push("the stream holds no unit entry; the units are not stated".to_owned());
        return scene;
    }
    let mut resolved = [None; 3];
    for ((position, quantity), slot) in SCENE_ENTRIES.into_iter().zip(&mut resolved) {
        let Some(entry) = entries.get(position) else {
            continue;
        };
        let by_name = UNIT_NAMES
            .iter()
            .find(|(name, of, _)| *name == entry.name && *of == quantity)
            .map(|(.., symbol)| *symbol);
        let scale = entry.scale.map(|scale| {
            if length_in_cm && quantity == Quantity::Length {
                scale / CM_PER_M
            } else {
                scale
            }
        });
        let by_scale = scale.and_then(|scale| unit_of_scale(scale, quantity));
        if let Some(symbol) = by_name {
            *slot = by_name;
            if by_scale != Some(symbol) {
                scene.conflicts.push(format!(
                    "the {} entry names `{}` and stores the SI scale {}; the name selects `{}`",
                    quantity.label(),
                    entry.name,
                    scale.map_or_else(|| "none".to_owned(), |scale| scale.to_string()),
                    symbol.name()
                ));
            }
            continue;
        }
        *slot = by_scale;
        scene.unrecognized.push(match by_scale {
            Some(symbol) => format!(
                "the {} entry names `{}`; its SI scale selects `{}`",
                quantity.label(),
                entry.name,
                symbol.name()
            ),
            None => format!(
                "the {} entry names `{}` with no known SI scale; the unit is not stated",
                quantity.label(),
                entry.name
            ),
        });
    }
    let [length, angle, mass] = resolved;
    scene.units = length.map(|length| UnitSystem {
        angle,
        mass,
        ..UnitSystem::new(length)
    });
    scene
}

fn unit_of_scale(scale: f64, quantity: Quantity) -> Option<UnitSymbol> {
    UNIT_SCALES
        .iter()
        .find(|(si, of, _)| *of == quantity && (scale - si).abs() <= EPS_SCALE_RELATIVE * si.abs())
        .map(|(.., symbol)| *symbol)
}

fn entries(payload: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut run: Vec<(usize, String)> = Vec::new();
    let mut run_end = None;
    let mut at = 0;
    while let Some(found) = find_from(payload, &NAME_MARKER, at) {
        let Some(count_at) = found.checked_add(NAME_MARKER.len()) else {
            break;
        };
        let Some(&count) = payload.get(count_at) else {
            break;
        };
        let Some(start) = count_at.checked_add(1) else {
            break;
        };
        let Some(byte_len) = usize::from(count).checked_mul(2) else {
            break;
        };
        let Some(end) = start.checked_add(byte_len) else {
            break;
        };
        let Some(text) = payload.get(start..end).map(utf16le_lossy) else {
            break;
        };
        if run_end != Some(found) {
            close_run(payload, &mut run, &mut entries);
        }
        run.push((found, text));
        run_end = Some(end);
        at = end;
    }
    close_run(payload, &mut run, &mut entries);
    entries
}

fn close_run(payload: &[u8], run: &mut Vec<(usize, String)>, entries: &mut Vec<Entry>) {
    if run.len() == ENTRY_STRINGS {
        let (at, name) = run.swap_remove(0);
        let scale = at
            .checked_sub(std::mem::size_of::<f64>())
            .and_then(|offset| View::f64_le_at(payload, offset));
        entries.push(Entry { scale, name });
    }
    run.clear();
}

fn legacy_entries(payload: &[u8]) -> Option<(u32, Vec<Entry>)> {
    if payload.len() < LEGACY_HEADER_LEN {
        return None;
    }
    let version = View::u32_le_at(payload, 0)?;
    if version != LEGACY_VERSION_CM && version != LEGACY_VERSION_M {
        return None;
    }
    let mut at = LEGACY_HEADER_LEN;
    let mut entries = Vec::with_capacity(LEGACY_ENTRY_COUNT);
    for _ in 0..LEGACY_ENTRY_COUNT {
        let scale =
            View::f64_le_at(payload, at).filter(|scale| scale.is_finite() && *scale > 0.0)?;
        at = at.checked_add(std::mem::size_of::<f64>())?;
        let name = ascii_string(payload, &mut at)?;
        if name.is_empty() {
            return None;
        }
        let _abbrev = ascii_string(payload, &mut at)?;
        let _precision = ascii_string(payload, &mut at)?;
        entries.push(Entry {
            scale: Some(scale),
            name,
        });
    }
    Some((version, entries))
}

/// The text of printable ASCII at `at` after its `u8` length. Moves `at` past it.
pub(crate) fn ascii_string(payload: &[u8], at: &mut usize) -> Option<String> {
    let length = usize::from(*payload.get(*at)?);
    let start = at.checked_add(1)?;
    let end = start.checked_add(length)?;
    let raw = payload.get(start..end)?;
    let text = printable_ascii(raw)?;
    *at = end;
    Some(text.to_owned())
}

pub(crate) fn printable_ascii(raw: &[u8]) -> Option<&str> {
    let printable = raw
        .iter()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_control());
    std::str::from_utf8(raw).ok().filter(|_| printable)
}

#[cfg(test)]
mod tests;
