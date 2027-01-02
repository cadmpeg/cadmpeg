// SPDX-License-Identifier: Apache-2.0
//! Parameter tables of the `Shape Data` stream (`ironcad.md` §6.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::transform::Transform;

use crate::placement::{marked_units, text_count};

/// Marker of a table that stores its byte length and UTF-16 formulas.
const SIZED: i32 = -4;
/// Markers of a table that stores no byte length and ASCII formulas.
const OPEN: [i32; 2] = [-3, -2];

const UNSET: u16 = 0x1000;
const ARRAY: u16 = 0x8000;

/// The shortest slot: four words, no formula, and three half-words.
const SLOT_LEN: usize = 22;
const FORMULA_LEN: usize = 8;

pub(crate) const ANCHOR_TABLE: u32 = 5;
/// The table of a placement item.
pub(crate) const PLACEMENT_TABLE: u32 = 6;
/// The bytes before the table of an anchor or a placement item.
pub(crate) const FRAME_PREFIX: usize = 4;

const EPS_AXIS: f64 = 1.0e-12;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Values {
    Real(Vec<f64>),
    Integer(Vec<i32>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slot {
    index: u32,
    count: usize,
    /// `None` where the slot stores no value.
    values: Option<Values>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParameterTable {
    pub(crate) kind: u32,
    slots: Vec<Slot>,
}

impl ParameterTable {
    /// Reads the table at the start of `bytes` and the offset after it.
    ///
    /// `None` where the bytes hold no table, where a slot type is not known,
    /// and where a sized table does not end at its stored length.
    pub(crate) fn read(bytes: &[u8]) -> Option<(Self, usize)> {
        let marker = View::i32_le_at(bytes, 0)?;
        let (mut at, end): (usize, Option<usize>) = match marker {
            SIZED => {
                let length = usize::try_from(View::u32_le_at(bytes, 4)?).ok()?;
                (8_usize, Some(length.checked_add(8)?))
            }
            _ if OPEN.contains(&marker) => (4_usize, None),
            _ => return None,
        };
        let bytes = match end {
            Some(end) => bytes.get(..end)?,
            None => bytes,
        };
        let kind = View::u32_le_at(bytes, at.checked_add(4)?)?;
        let count = View::u32_le_at(bytes, at.checked_add(12)?)?;
        at = at.checked_add(16)?;
        let count = bounded_len(u64::from(count), SLOT_LEN, bytes.get(at..)?.len())?;
        let mut slots = Vec::new();
        for _ in 0..count {
            let (slot, next) = slot(bytes, at, end.is_some())?;
            slots.push(slot);
            at = next;
        }
        end.is_none_or(|end| end == at)
            .then_some((Self { kind, slots }, at))
    }

    fn slot(&self, index: u32) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.index == index)
    }

    /// The number of the one element of slot `index`. A slot without a value
    /// is `0`.
    pub(crate) fn real(&self, index: u32) -> Option<f64> {
        match self.reals(index)?.as_slice() {
            [value] => Some(*value),
            _ => None,
        }
    }

    /// The numbers of slot `index`. The elements of a slot without a value are
    /// `0`.
    pub(crate) fn reals(&self, index: u32) -> Option<Vec<f64>> {
        let slot = self.slot(index)?;
        match &slot.values {
            None => {
                let mut zeros = Vec::new();
                for _ in 0..slot.count {
                    zeros.push(0.0);
                }
                Some(zeros)
            }
            Some(Values::Real(values)) => Some(values.clone()),
            Some(Values::Integer(_)) => None,
        }
    }

    /// The stored integer of slot `index`.
    pub(crate) fn integer(&self, index: u32) -> Option<i32> {
        match self.slot(index)?.values.as_ref()? {
            Values::Integer(values) => values.first().copied(),
            Values::Real(_) => None,
        }
    }

    /// Whether slot `index` stores a value.
    pub(crate) fn is_set(&self, index: u32) -> bool {
        self.slot(index).is_some_and(|slot| slot.values.is_some())
    }

    /// The indices of the slots that store a value.
    pub(crate) fn set(&self) -> impl Iterator<Item = u32> + '_ {
        self.slots
            .iter()
            .filter(|slot| slot.values.is_some())
            .map(|slot| slot.index)
    }
}

fn slot(bytes: &[u8], mut at: usize, wide: bool) -> Option<(Slot, usize)> {
    let index = View::u32_le_at(bytes, at.checked_add(4)?)?;
    let elements = usize::try_from(View::u32_le_at(bytes, at.checked_add(8)?)?).ok()?;
    let formulas = View::u32_le_at(bytes, at.checked_add(12)?)?;
    at = at.checked_add(16)?;
    let formulas = bounded_len(u64::from(formulas), FORMULA_LEN, bytes.get(at..)?.len())?;
    for _ in 0..formulas {
        let has_text = View::u32_le_at(bytes, at.checked_add(4)?)? != 0;
        at = at.checked_add(FORMULA_LEN)?;
        if has_text {
            at = after_text(bytes, at, wide)?;
        }
    }
    let kind = View::u16_le_at(bytes, at)?;
    let count = usize::from(View::u16_le_at(bytes, at.checked_add(2)?)?);
    let flags = View::u16_le_at(bytes, at.checked_add(4)?)?;
    at = at.checked_add(6)?;
    let width = match kind & !ARRAY {
        1 | 2 | 4 => 8,
        0x100 | 0x200 => 4,
        _ => return None,
    };
    let is_array = kind & ARRAY != 0;
    let values = match flags {
        UNSET => None,
        0 if elements == count || (is_array && count <= elements) => {
            let stored = take_at(bytes, &mut at, count.checked_mul(width)?)?;
            Some(if width == 8 {
                Values::Real(
                    stored
                        .chunks_exact(8)
                        .map(|value| View::f64_le_at(value, 0).filter(|value| value.is_finite()))
                        .collect::<Option<_>>()?,
                )
            } else {
                Values::Integer(
                    stored
                        .chunks_exact(4)
                        .map(|value| View::i32_le_at(value, 0))
                        .collect::<Option<_>>()?,
                )
            })
        }
        _ => return None,
    };
    let slot = Slot {
        index,
        count,
        values,
    };
    Some((slot, at))
}

/// The offset after the text at `at`: a counted UTF-16 name behind the name
/// marker when `wide`, a counted ASCII name otherwise.
fn after_text(bytes: &[u8], at: usize, wide: bool) -> Option<usize> {
    if wide {
        return marked_units(bytes, at).map(|(_, end)| end);
    }
    let (units, at) = text_count(bytes, at)?;
    let end = at.checked_add(units)?;
    (end <= bytes.len()).then_some(end)
}

/// The rigid or reflected map of a placement or anchor table: an optional
/// reflection of the local X axis (`slot 9 == 1`), a rotation about an axis
/// through the origin, and then a translation. A slot without a value is `0`.
pub(crate) fn frame(table: &ParameterTable, scale: f64) -> Option<Transform> {
    if ![ANCHOR_TABLE, PLACEMENT_TABLE].contains(&table.kind) {
        return None;
    }
    let value = |slot: u32| table.real(slot).unwrap_or(0.0);
    let reflect = if table.kind == PLACEMENT_TABLE {
        match table.integer(9) {
            None | Some(0) => 1.0,
            Some(1) => -1.0,
            Some(_) => return None,
        }
    } else {
        1.0
    };
    let turn = rotation([value(4), value(5), value(6)], value(7));
    Transform::affine([
        [
            reflect * turn[0][0],
            turn[0][1],
            turn[0][2],
            value(1) * scale,
        ],
        [
            reflect * turn[1][0],
            turn[1][1],
            turn[1][2],
            value(2) * scale,
        ],
        [
            reflect * turn[2][0],
            turn[2][1],
            turn[2][2],
            value(3) * scale,
        ],
    ])
}

/// The rotation by `angle` about `axis`, the identity where either is zero.
fn rotation(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let norm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if norm < EPS_AXIS || angle.abs() < EPS_AXIS {
        return identity;
    }
    let Some(unit) = cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
        axis[0] / norm,
        axis[1] / norm,
        axis[2] / norm,
    )) else {
        return identity;
    };
    let Some(rigid) = cadmpeg_ir::transform::Turn::new(unit, angle)
        .transform(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
    else {
        return identity;
    };
    let rows = Transform::from(rigid).affine_rows();
    [
        [rows[0][0], rows[0][1], rows[0][2]],
        [rows[1][0], rows[1][1], rows[1][2]],
        [rows[2][0], rows[2][1], rows[2][2]],
    ]
}

#[cfg(test)]
mod tests;
