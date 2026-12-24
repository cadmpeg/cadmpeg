// SPDX-License-Identifier: Apache-2.0
//! Decode analytic, NURBS, and surface-intersection geometry records from
//! Parasolid neutral-binary data.
//!
//! [`crate::xt::topology::Graph`] frames the fixed records and owns their
//! bytes. This module reads the carrier of a framed plane, cylinder, cone,
//! sphere, torus, line, circle, or ellipse, and validates finite values,
//! radii, and direction vectors before it returns one.
//!
//! Parasolid stores these fields as big-endian metre values. Returned coordinates
//! and radii are in millimetres; unit vectors and curve parameters are unchanged.
//!
//! The shared carrier layer decodes NURBS surfaces, curves, and parameter-space
//! curves in [`nurbs`], and bounded surface-intersection constructions in
//! [`intersection`]. Blend-surface evaluation and inversion live in [`blend`],
//! model-wide adaptive geometry accounting in [`geometry_work`], and certified
//! local NURBS fits in the `nurbs_fit` submodule. Axis-revolution inversion
//! lives in the `revolution` submodule. Embedded mesh surfaces live in
//! `mesh` and polyline curves in `polyline`. NURBS descriptor offsets and payload tags
//! come from the host `NurbsLayout`.
//! Intersection chart preamble lengths come from the host
//! `ChartLayout`.
#![deny(clippy::disallowed_methods)]

pub mod blend;
pub mod geometry_work;
pub mod intersection;
pub(crate) mod mesh;
pub mod nurbs;
pub(crate) mod nurbs_fit;
pub mod offset;
pub mod pcurves;
pub(crate) mod polyline;
mod revolution;
pub mod support_uv;
mod sweep;

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::{
    procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};

use crate::geometry::{Analytic, Refusal};
use crate::records::primary::Node;
use crate::xt::node_kind::NodeKind;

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

/// The definition of the procedural surface that `surface` is, or offsets
/// through fewer than `depth` links, and whether an offset lies between them.
fn offset_basis<'a>(
    index: &'a ModelIndex<'_>,
    surface: &SurfaceId,
    depth: usize,
) -> Option<(&'a ProceduralSurfaceDefinition, bool)> {
    let mut current = index.surfaces(surface.as_str(), StandardIndex)?;
    let mut offset = false;
    for _ in 0..depth {
        let SurfaceGeometry::Procedural { construction, .. } = &current.geometry else {
            return None;
        };
        let procedural = index.procedural_surfaces(construction.as_str(), StandardIndex)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::Offset(definition) => {
                offset = true;
                current = index.surfaces(definition.support().as_str(), StandardIndex)?;
            }
            definition => return Some((definition, offset)),
        }
    }
    None
}

/// Why a fixed analytic surface record has no surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceRefusal {
    /// The shared analytic decoder refuses the value fields.
    Analytic(Refusal),
}

fn analytic(record: &[u8], kind: NodeKind, shift: usize) -> Result<Analytic, Refusal> {
    let code = u16::from(kind.code());
    let count = crate::geometry::value_count(code).ok_or(Refusal::Fields)?;
    let mut values = [0.0; 12];
    for (index, value) in values.iter_mut().take(count).enumerate() {
        *value = View::f64_be_at(record, shift + 19 + index * 8).ok_or(Refusal::Fields)?;
    }
    crate::geometry::analytic(code, values.get(..count).ok_or(Refusal::Fields)?)
}

/// Decode a graph-owned analytic surface at its resolved payload shift.
///
/// The flag reports a torus whose stored major radius is negative; its
/// geometry uses the magnitude and its parameter frame is reversed.
pub(crate) fn decode_surface_record(
    record: &[u8],
    kind: NodeKind,
    shift: usize,
) -> Result<(SurfaceGeometry, bool), SurfaceRefusal> {
    match analytic(record, kind, shift).map_err(SurfaceRefusal::Analytic)? {
        Analytic::Surface {
            geometry,
            negative_major,
        } => Ok((geometry, negative_major)),
        Analytic::Curve(_) => Err(SurfaceRefusal::Analytic(Refusal::Fields)),
    }
}

/// Decode a graph-owned analytic curve at its resolved payload shift.
#[must_use]
pub(crate) fn decode_curve_record(
    record: &[u8],
    kind: NodeKind,
    shift: usize,
) -> Option<CurveGeometry> {
    match analytic(record, kind, shift).ok()? {
        Analytic::Curve(geometry) => Some(geometry),
        Analytic::Surface { .. } => None,
    }
}

#[cfg(test)]
mod tests;
