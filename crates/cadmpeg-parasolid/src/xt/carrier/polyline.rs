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

use crate::records::primary::Node;
use crate::records::PrimaryRecords;

/// The polyline curve node type.
const POLYLINE: u16 = 200;
/// The polyline data node type.
const POLYLINE_DATA: u16 = 185;
/// The point-values node type that holds the polyline positions.
const POINT_VALUES: u16 = 85;
/// Model-space millimetres per Parasolid metre.
const MILLIMETRES_PER_METRE: f64 = 1000.0;
/// The fewest positions of one polyline.
const MINIMUM_POSITIONS: usize = 2;

/// A polyline states its positions without a chordal deviation.
pub(crate) const SOURCE_CHORDAL_DEFLECTION: f64 = 0.0;

/// One decoded polyline curve.
pub(crate) struct Polyline {
    /// Stream-local identity of the POLYLINE node.
    pub(crate) xmt: u32,
    /// Byte offset of the POLYLINE node within the stream.
    pub(crate) pos: usize,
    /// Whether the record sense is negative.
    pub(crate) reversed: bool,
    /// The curve in model millimetres with its source parameters.
    pub(crate) geometry: PolylineCurve,
}

/// One POLYLINE record that states no usable curve.
pub(crate) struct PolylineRefusal {
    /// Byte offset of the POLYLINE node within the stream.
    pub(crate) pos: usize,
    /// Why the record has no curve.
    pub(crate) cause: &'static str,
}

/// All polyline curves and refusals decoded from one stream.
#[derive(Default)]
pub(crate) struct Parsed {
    /// Decoded polyline curves.
    pub(crate) curves: Vec<Polyline>,
    /// POLYLINE records with no usable curve.
    pub(crate) refusals: Vec<PolylineRefusal>,
}

/// Reads every POLYLINE record of one primary stream.
#[must_use]
pub(crate) fn parse(stream: &[u8]) -> Parsed {
    let Some(records) = PrimaryRecords::read(stream).ok().flatten() else {
        return Parsed::default();
    };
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

/// Decodes the positions of one POLYLINE record.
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

/// Resolves a pointer field to a node of `kind`.
fn linked<'a>(
    nodes: &BTreeMap<u32, Node<'a>>,
    pointer: Option<u32>,
    kind: u16,
    cause: &'static str,
) -> Result<Node<'a>, &'static str> {
    let node = pointer
        .and_then(|index| nodes.get(&index).copied())
        .ok_or(cause)?;
    (node.kind() == kind)
        .then_some(node)
        .ok_or("names a node of another kind")
}

#[cfg(test)]
mod tests;
