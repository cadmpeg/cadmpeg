// SPDX-License-Identifier: Apache-2.0
//! The typed slots of feature objects (`docs/formats/solidedge.md` §6): the
//! reference words, the stored scalars and vectors, and the side codes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;

use crate::layout::{assembly_ratio_value, double_value};
use crate::psm::{Cluster, Object, TypeTable};

use ScalarSlot::{Double, JDim, Measure};

pub(crate) const EPS_CODE: f64 = 1e-9;
pub(crate) const TAG_ONE: u32 = 0x10;
pub(crate) const TAG_LIST: u32 = 0x8000_0010;
pub(crate) const MARK_REF: u32 = 0x8000_0000;
pub(crate) const MARK_ALT: u32 = 0x4000_0000;
pub(crate) const DOUBLE_CLASS: &str = "Double Value Object";
pub(crate) const DOUBLE_CLASSES: [&str; 2] = [DOUBLE_CLASS, "CLSID_JDoubleValue"];
pub(crate) const DIMENSION_CLASS: &str = "CLSID_JDim";
/// The side values (§6.2).
pub(crate) const SIDE_AGAINST: f64 = 1.0;
pub(crate) const SIDE_ALONG: f64 = 2.0;
pub(crate) const SIDE_BOTH: f64 = 3.0;

pub(crate) fn is(value: f64, code: f64) -> bool {
    (value - code).abs() <= EPS_CODE
}

/// Whether an extent with the side value `side` runs against the profile normal,
/// and whether it runs to both sides (§6.2).
pub(crate) fn profile_side(side: f64) -> Result<(bool, bool), String> {
    let (against, both) = (is(side, SIDE_AGAINST), is(side, SIDE_BOTH));
    if !against && !both && !is(side, SIDE_ALONG) {
        return Err(format!("the side value {side} is not 1, 2 or 3"));
    }
    Ok((against, both))
}

/// Whether a one-sided value (`1` or `2`) runs against the reference normal (§6.2).
pub(crate) fn single_side(side: f64) -> Result<bool, String> {
    match profile_side(side) {
        Ok((against, false)) => Ok(against),
        _ => Err(format!("the side value {side} is not 1 or 2")),
    }
}

/// The bytes of a slot before its identifier (§6.1).
pub(crate) const SLOT_HEADER_LEN: usize = 8;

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

pub(crate) fn named<'a, 't>(
    cluster: &Cluster<'a>,
    types: &'t TypeTable,
    id: u32,
    what: &str,
) -> Result<(Object<'a>, &'t str), String> {
    if id == 0 {
        return Err(format!("the {what} slot names no object"));
    }
    let object = cluster
        .object(id)
        .ok_or_else(|| format!("the {what} object {id:#x} is not in the cluster"))?;
    let class = types
        .class_name(object.form, object.flags)
        .ok_or_else(|| format!("the {what} object {id:#x} has no class"))?;
    Ok((object, class))
}

pub(crate) fn real_at(object: &Object<'_>, at: usize, what: &str) -> Result<f64, String> {
    View::f64_le_at(object.bytes, at)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("the {what} object does not hold a finite value"))
}

/// The value of a `CLSID_JDim` (§7.1).
pub(crate) fn dimension_value(object: &Object<'_>, what: &str) -> Result<f64, String> {
    crate::dimension::value(object.bytes)
        .ok_or_else(|| format!("the {what} object is not a readable dimension"))
}

/// The class of the object that a scalar slot names: a `JDouble`, a dimension,
/// or either of them.
#[derive(Clone, Copy)]
pub(crate) enum ScalarSlot {
    Double,
    JDim,
    Measure,
}

pub(crate) fn scalar_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    scalar_value(cluster, types, id, "", Measure).ok()
}

pub(crate) fn double_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    scalar_value(cluster, types, id, "", Double).ok()
}

pub(crate) fn is_double_class(class: &str) -> bool {
    DOUBLE_CLASSES.contains(&class) || class == "JDoubleValue"
}

/// The value of the object `id` that a scalar slot of `kind` names (§6.1,
/// §7.1).
pub(crate) fn scalar_value(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
    what: &str,
    kind: ScalarSlot,
) -> Result<f64, String> {
    const _: () = assert!(double_value::VALUE == assembly_ratio_value::VALUE);
    let (found, class) = named(cluster, types, id, what)?;
    match (class, kind) {
        (class, Double | Measure) if is_double_class(class) => {
            real_at(&found, double_value::VALUE, what)
        }
        (DIMENSION_CLASS, JDim | Measure) => dimension_value(&found, what),
        _ => Err(format!("the {what} object is of class {class}")),
    }
}

/// The direction of `axis` where its length is one within `tolerance`.
pub(crate) fn unit_axis(axis: Vector3, tolerance: f64) -> Option<UnitVector3> {
    ((axis.norm() - 1.0).abs() <= tolerance)
        .then(|| UnitVector3::normalized(axis))
        .flatten()
}

/// A stored unit vector and a second one square to it, where their lengths are
/// one within `unit` and the product of their directions is zero within
/// `square`. The second direction is made square to the first.
pub(crate) fn unit_axes(
    [first, second]: [Vector3; 2],
    unit: f64,
    square: f64,
) -> Option<[UnitVector3; 2]> {
    let first = unit_axis(first, unit)?;
    let second = *unit_axis(second, unit)?.as_raw();
    if first.as_raw().dot(second).abs() > square {
        return None;
    }
    Some([first, first.perpendicular_direction(second)?])
}

pub(crate) fn vec3_at(bytes: &[u8], at: usize) -> Option<Vector3> {
    let x = View::f64_le_at(bytes, at)?;
    let y = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let z = View::f64_le_at(bytes, at.checked_add(16)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

#[cfg(test)]
mod tests {
    use super::unit_axes;
    use cadmpeg_ir::math::Vector3;

    /// The angle decides, and not the lengths within their tolerance.
    #[test]
    fn two_axes_are_square_by_their_directions() {
        const TOLERANCE: f64 = 1e-6;
        for (length, cosine, square) in [
            (1.0 + 9e-7, TOLERANCE * (1.0 - 5e-7), true),
            (1.0 - 9e-7, TOLERANCE * (1.0 + 5e-7), false),
        ] {
            let first = Vector3::new(length, 0.0, 0.0);
            let second = Vector3::new(cosine, (1.0 - cosine * cosine).sqrt(), 0.0).scale(length);
            assert_eq!(
                unit_axes([first, second], TOLERANCE, TOLERANCE).is_some(),
                square
            );
        }
    }
}
