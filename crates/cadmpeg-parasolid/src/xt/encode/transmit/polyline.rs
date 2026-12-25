// SPDX-License-Identifier: Apache-2.0
//! POLYLINE curve records of the transmit writer.
//!
//! A polyline curve becomes one type-200 POLYLINE record that names a type-185
//! `POLYLINE_DATA` record, which names a `POINT_VALUES` record of the positions
//! in metres. The polyline parameter at position `i` is `base_parm + i`. A
//! polyline whose last position repeats its first states `closed`. The
//! polyline types are absent from base 13006, so the stream declares them at
//! their first use.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::sampled::PolylineCurve;

use super::super::EmitterProfile;
use super::declaration::{declare, pointer, value, Descriptor};
use super::{metres_vec, node, node_with_count, Sink};

const POLYLINE: u16 = 200;
const POLYLINE_DATA: u16 = 185;
const POINT_VALUES: u16 = 85;

pub(super) const MAXIMUM_NODE_TYPE: u16 = POLYLINE;

const POLYLINE_FIELDS: [Descriptor; 8] = [
    value("node_id", "d"),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    value("sense", "c"),
    pointer("data", 185),
];

const POLYLINE_DATA_FIELDS: [Descriptor; 4] = [
    value("n_pvecs", "d"),
    value("closed", "l"),
    value("base_parm", "f"),
    pointer("pvec", 85),
];

pub(super) fn declaration(kind: u16) -> Option<Vec<u8>> {
    let (name, description, fields): (&str, &str, &[Descriptor]) = match kind {
        POLYLINE => ("POLYLINE", "Polyline", &POLYLINE_FIELDS),
        POLYLINE_DATA => ("POLYLINE_DATA", "Polyline data", &POLYLINE_DATA_FIELDS),
        _ => return None,
    };
    declare(name, description, fields)
}

#[derive(Clone)]
pub(super) struct PolylinePlan {
    pub(super) data: u32,
    pub(super) values: u32,
}

pub(super) fn base_parameter(polyline: &PolylineCurve) -> Result<f64, CodecError> {
    let refused = || {
        CodecError::NotImplemented(
            "the XT polyline writer states only parameters that step by one".to_owned(),
        )
    };
    let base = polyline.parameter_at(0).ok_or_else(refused)?.get();
    for index in 0..polyline.point_count() {
        let parameter = polyline.parameter_at(index).ok_or_else(refused)?.get();
        let expected = cadmpeg_core::convert::f64_from_index(index)
            .map(|offset| base + offset)
            .ok_or_else(refused)?;
        if parameter.to_bits() != expected.to_bits() {
            return Err(refused());
        }
    }
    Ok(base)
}

pub(super) fn write(
    out: &mut Sink,
    profile: &EmitterProfile<'_>,
    xmt: u32,
    owner: u32,
    polyline: &PolylineCurve,
    plan: &PolylinePlan,
) -> Result<(), CodecError> {
    let base = base_parameter(polyline)?;
    let count = u32::try_from(polyline.point_count())
        .map_err(|_| CodecError::malformed("XT polyline position count does not fit u32"))?;
    let closed = polyline
        .point_count()
        .checked_sub(1)
        .is_some_and(|last| last > 0 && polyline.point_at(0) == polyline.point_at(last));
    node(out, POLYLINE, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        f.ptr(plan.data)
    })?;
    node(out, POLYLINE_DATA, plan.data, |f| {
        f.u32(count);
        f.byte(u8::from(closed));
        f.real(base);
        f.ptr(plan.values)
    })?;
    node_with_count(out, POINT_VALUES, Some(count), plan.values, |f| {
        for point in polyline.points() {
            f.vector(metres_vec(point.get(), profile));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
