// SPDX-License-Identifier: Apache-2.0
//! Parasolid polyline curves.
//!
//! A POLYLINE record names a `POLYLINE_DATA` record, which names a
//! `POINT_VALUES` record that holds the polyline positions in metres. The
//! reader resolves the linked nodes by their schema field names and returns
//! millimetre-space samples with the parameter `base_parm + i` at position
//! `i`. Refusals carry the record offset and a fixed cause a host reports.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
use cadmpeg_ir::math::Point3;

use super::linked;
use crate::records::node_type::{POINT_VALUES, POLYLINE, POLYLINE_DATA};
use crate::records::primary::Node;
use crate::records::PrimaryRecords;

use crate::precision::MM_PER_METRE as MILLIMETRES_PER_METRE;
const MINIMUM_POSITIONS: usize = 2;

pub(crate) const SOURCE_CHORDAL_DEFLECTION: f64 = 0.0;

pub(crate) struct Polyline {
    pub(crate) xmt: u32,
    pub(crate) pos: usize,
    pub(crate) reversed: bool,
    pub(crate) geometry: PolylineCurve,
}

pub(crate) struct PolylineRefusal {
    pub(crate) pos: usize,
    pub(crate) cause: &'static str,
}

#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) curves: Vec<Polyline>,
    pub(crate) refusals: Vec<PolylineRefusal>,
}

#[must_use]
pub(crate) fn parse(records: &PrimaryRecords<'_>) -> Parsed {
    let mut parsed = Parsed::default();
    if !records.nodes().any(|node| node.kind() == POLYLINE) {
        return parsed;
    }
    let nodes: BTreeMap<u32, Node<'_>> = records.nodes().map(|node| (node.index(), node)).collect();
    for polyline in records.nodes().filter(|node| node.kind() == POLYLINE) {
        match curve(&polyline, &nodes) {
            Ok(curve) => parsed.curves.push(curve),
            Err(cause) => parsed.refusals.push(PolylineRefusal {
                pos: polyline.range().start,
                cause,
            }),
        }
    }
    parsed
}

fn curve(polyline: &Node<'_>, nodes: &BTreeMap<u32, Node<'_>>) -> Result<Polyline, &'static str> {
    let reversed = match polyline.char("sense") {
        Some(b'+') => false,
        Some(b'-') => true,
        _ => return Err("states a sense other than + or -"),
    };
    let data = linked(
        nodes,
        polyline.pointer("data"),
        POLYLINE_DATA,
        "names no polyline data",
    )?;
    let count = data
        .integer("n_pvecs")
        .and_then(|count| usize::try_from(count).ok())
        .ok_or("states no position count")?;
    if count < MINIMUM_POSITIONS {
        return Err("states fewer than two positions");
    }
    let base = data
        .real("base_parm")
        .filter(|base| base.is_finite())
        .ok_or("states no finite base parameter")?;
    let values = linked(
        nodes,
        data.pointer("pvec"),
        POINT_VALUES,
        "names no position values",
    )?;
    let positions = values
        .vectors("values")
        .ok_or("states position values without vectors")?;
    let positions = positions
        .get(..count)
        .ok_or("states more positions than its values carry")?;
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(count)
        .map_err(|_| "states more positions than memory admits")?;
    let mut previous = None;
    for (index, position) in positions.iter().enumerate() {
        let parameter = cadmpeg_core::convert::f64_from_index(index)
            .map(|offset| base + offset)
            .filter(|parameter| previous.is_none_or(|previous| *parameter > previous))
            .ok_or("states a base parameter that does not separate its positions")?;
        let point = Point3::new(
            position[0] * MILLIMETRES_PER_METRE,
            position[1] * MILLIMETRES_PER_METRE,
            position[2] * MILLIMETRES_PER_METRE,
        );
        if !point.is_finite() {
            return Err("states a non-finite position");
        }
        samples.push(PolylineVertex { parameter, point });
        previous = Some(parameter);
    }
    let geometry = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: samples
                .try_into()
                .map_err(|_| "states fewer than two positions")?,
        },
        SOURCE_CHORDAL_DEFLECTION,
    )
    .map_err(|_| "states positions that form no polyline")?;
    Ok(Polyline {
        xmt: polyline.index(),
        pos: polyline.range().start,
        reversed,
        geometry,
    })
}

#[cfg(test)]
mod tests;
