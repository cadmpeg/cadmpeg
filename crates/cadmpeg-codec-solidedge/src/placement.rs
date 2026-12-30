// SPDX-License-Identifier: Apache-2.0
//! Stored rigid placements: a rotation, a translation in metres, and a unit
//! word (`docs/formats/solidedge.md` §9.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::transform::Transform;

use crate::units::MM_PER_M;

const EPS_ORTHO: f64 = 1e-6;
const EPS_UNIT: f64 = 1e-9;

pub(crate) fn stored_matrix(
    bytes: &[u8],
    rotation: usize,
    translation: usize,
    unit: usize,
) -> Result<Transform, String> {
    let (Some(r), Some(t), Some([unit])) = (
        View::finite_f64s_le_at::<9>(bytes, rotation),
        View::finite_f64s_le_at::<3>(bytes, translation),
        View::finite_f64s_le_at::<1>(bytes, unit),
    ) else {
        return Err("the rotation or translation holds a value that is not finite".into());
    };
    if (unit - 1.0).abs() > EPS_UNIT {
        return Err("the word after the translation is not 1".into());
    }
    // CADIR rows are the columns of the stored rotation (§9.2).
    let rows = [
        [r[0], r[3], r[6], t[0] * MM_PER_M],
        [r[1], r[4], r[7], t[1] * MM_PER_M],
        [r[2], r[5], r[8], t[2] * MM_PER_M],
    ];
    Transform::affine(rows).ok_or_else(|| "the placement is not finite".into())
}

pub(crate) fn rigid(stored: Transform) -> Option<Transform> {
    stored.nearest_rigid(EPS_ORTHO).map(Transform::from)
}

pub(crate) fn placement(
    bytes: &[u8],
    rotation: usize,
    translation: usize,
    unit: usize,
) -> Result<Transform, String> {
    rigid(stored_matrix(bytes, rotation, translation, unit)?)
        .ok_or_else(|| "the rotation is not orthonormal with determinant +1".into())
}
