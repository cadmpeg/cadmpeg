// SPDX-License-Identifier: Apache-2.0
//! The unit profile normal behind the operation fields of an Extrude scope
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::math::Vector3;

use crate::bytes::f64s_at;
use crate::design::decode::scopes::prologue_fields::{unit_normal_at, PROFILE_NORMAL_UNIT_EPS};
use crate::layout::current_extrude_operation_fields as fields;
use crate::records::feature::extrude::opposed_normal::DesignExtrudeOpposedNormal;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

/// The profile normal that the scope with `prologue` stores in `bytes`, and its
/// byte offset.
pub(crate) fn pick_normal(bytes: &[u8], prologue: DesignExtrudePrologue) -> Option<(Vector3, u64)> {
    let normal_offset = normal_offset(prologue)?;
    let at = usize::try_from(normal_offset).ok()?;
    let zeros = at.checked_sub(fields::PROFILE_NORMAL - fields::ZERO_RUN_3)?;
    if bytes.get(zeros..at)? != [0; 3] {
        return None;
    }
    unit_normal_at(bytes, at)?;
    let [x, y, z] = f64s_at::<3>(bytes, at)?;
    Some((Vector3::new(x, y, z), normal_offset))
}

fn normal_offset(prologue: DesignExtrudePrologue) -> Option<u64> {
    if matches!(prologue, DesignExtrudePrologue::LegacyDistance { .. }) {
        return None;
    }
    prologue
        .operation_offset()
        .checked_add(u64_from_index(fields::PROFILE_NORMAL))
}

/// Whether a scope with `prologue` can state `opposed`: no direction reversal,
/// a unit normal at its place, and a side of the caps only for a one-sided
/// distance.
pub(crate) fn opposed_normal_admitted(
    opposed: DesignExtrudeOpposedNormal,
    prologue: DesignExtrudePrologue,
) -> bool {
    let squared = opposed.normal.dot(opposed.normal);
    !prologue.direction_reversed()
        && normal_offset(prologue) == Some(opposed.normal_offset)
        && (squared - 1.0).abs() <= PROFILE_NORMAL_UNIT_EPS
        && (opposed.caps.is_none()
            || prologue.extent() == Some(DesignExtrudeExtent::OneSidedDistance))
}

#[cfg(test)]
mod tests;
