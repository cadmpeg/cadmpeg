// SPDX-License-Identifier: Apache-2.0
//! The typed slots of feature objects (`docs/formats/solidedge.md` §6): the
//! reference words, the stored scalars and vectors, and the side codes.

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Vector3;

use crate::layout::double_value;
use crate::psm::{Cluster, TypeTable};

pub(crate) const EPS_CODE: f64 = 1e-9;
pub(crate) const TAG_ONE: u32 = 0x10;
pub(crate) const TAG_LIST: u32 = 0x8000_0010;
pub(crate) const MARK_REF: u32 = 0x8000_0000;
pub(crate) const MARK_ALT: u32 = 0x4000_0000;
pub(crate) const DOUBLE_CLASS: &str = "Double Value Object";
pub(crate) const DIMENSION_CLASS: &str = "CLSID_JDim";
/// The side values (§6.2).
pub(crate) const SIDE_AGAINST: f64 = 1.0;
pub(crate) const SIDE_ALONG: f64 = 2.0;
pub(crate) const SIDE_BOTH: f64 = 3.0;

pub(crate) fn is(value: f64, code: f64) -> bool {
    (value - code).abs() <= EPS_CODE
}

pub(crate) fn has_slot_header(bytes: &[u8], at: usize) -> bool {
    View::u32_le_at(bytes, at) == Some(TAG_ONE)
        && at
            .checked_add(4)
            .and_then(|next| View::u32_le_at(bytes, next))
            == Some(MARK_REF)
}

/// The identifier of the slot `(TAG_ONE, mark, id)` at `at`.
pub(crate) fn typed_one_slot(bytes: &[u8], at: usize) -> Option<u32> {
    let mark = View::u32_le_at(bytes, at.checked_add(4)?)?;
    (View::u32_le_at(bytes, at)? == TAG_ONE && matches!(mark, MARK_REF | MARK_ALT))
        .then(|| View::u32_le_at(bytes, at.checked_add(8)?))?
}

/// The identifier of the one-entry list `(TAG_LIST, 1, MARK_REF, id)` at `at`.
pub(crate) fn typed_list1_slot(bytes: &[u8], at: usize) -> Option<u32> {
    (View::u32_le_at(bytes, at)? == TAG_LIST
        && View::u32_le_at(bytes, at.checked_add(4)?)? == 1
        && View::u32_le_at(bytes, at.checked_add(8)?)? == MARK_REF)
        .then(|| View::u32_le_at(bytes, at.checked_add(12)?))?
}

pub(crate) fn scalar_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    if id == 0 {
        return None;
    }
    let target = cluster.object(id)?;
    match types.class_name(target.form, target.flags) {
        Some(DOUBLE_CLASS) => double_object(cluster, types, id),
        Some(DIMENSION_CLASS) => crate::dimension::value(target.bytes),
        _ => None,
    }
}

pub(crate) fn double_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    cluster
        .object_of_class(types, id, DOUBLE_CLASS)
        .and_then(|target| View::f64_le_at(target.bytes, double_value::VALUE))
        .filter(|value| value.is_finite())
}

pub(crate) fn vec3_at(bytes: &[u8], at: usize) -> Option<Vector3> {
    let x = View::f64_le_at(bytes, at)?;
    let y = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let z = View::f64_le_at(bytes, at.checked_add(16)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}
