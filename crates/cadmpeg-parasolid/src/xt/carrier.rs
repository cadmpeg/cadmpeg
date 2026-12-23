// SPDX-License-Identifier: Apache-2.0
//! Decode point, analytic, NURBS, and surface-intersection geometry records
//! from Parasolid neutral-binary data.
//!
//! The scanners recognize complete fixed records for points; planes, cylinders,
//! cones, spheres, and tori; and lines, circles, and ellipses. They validate
//! record bounds, finite values, radii, and direction vectors before returning a
//! carrier.
//!
//! Parasolid stores these fields as big-endian metre values. Returned coordinates
//! and radii are in millimetres; unit vectors and curve parameters are unchanged.
//! Fixed-record framing resolves the optional envelope escape, every extended
//! XMT in the common header, and the record boundary before geometry validation.
//! The scanners take the host [`FixedLayout`] so
//! record lengths and payload shifts stay host data.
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
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_ir::units::FinitePoint3;

use crate::geometry::{Analytic, Refusal};
use crate::records::primary::Node;
use crate::xt::framing::{
    fixed_record_boundary, fixed_record_candidates, skip_sequence_at, FixedRecordFrame,
};
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;
use crate::xt::vec3_at::vec3_be_at;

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

/// The analytic surface type tags and their fixed record lengths ([spec §4.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md#41-fixed-record-families)).
enum AnalyticRecord {
    Point(FinitePoint3),
    Surface(SurfaceGeometry),
    Curve(CurveGeometry),
}

/// Decode validated point records in source order.
///
/// Positions are returned in millimetres. Malformed candidates are skipped.
#[must_use]
pub fn points(layout: &dyn FixedLayout, stream: &[u8]) -> Vec<FinitePoint3> {
    analytic_records(layout, stream, |record| match record {
        AnalyticRecord::Point(point) => Some(point),
        AnalyticRecord::Surface(_) | AnalyticRecord::Curve(_) => None,
    })
}

/// Decode validated analytic surface records in source order.
#[must_use]
pub fn surfaces(layout: &dyn FixedLayout, stream: &[u8]) -> Vec<SurfaceGeometry> {
    analytic_records(layout, stream, |record| match record {
        AnalyticRecord::Surface(surface) => Some(surface),
        AnalyticRecord::Point(_) | AnalyticRecord::Curve(_) => None,
    })
}

/// Decode validated analytic curve records in source order.
#[must_use]
pub fn curves(layout: &dyn FixedLayout, stream: &[u8]) -> Vec<CurveGeometry> {
    analytic_records(layout, stream, |record| match record {
        AnalyticRecord::Curve(curve) => Some(curve),
        AnalyticRecord::Point(_) | AnalyticRecord::Surface(_) => None,
    })
}

fn analytic_records<T>(
    layout: &dyn FixedLayout,
    stream: &[u8],
    mut project: impl FnMut(AnalyticRecord) -> Option<T>,
) -> Vec<T> {
    let mut out = Vec::new();
    let mut p = 0usize;
    while p + 2 <= stream.len() {
        if stream[p] != 0x00 {
            p += 1;
            continue;
        }
        let Ok(kind) = NodeKind::try_from(stream[p + 1]) else {
            p += 1;
            continue;
        };
        if !is_analytic_kind(kind) {
            p += 1;
            continue;
        }
        let frames = fixed_record_candidates(layout, stream, p, kind);
        let mut candidates = [None, None];
        for (slot, frame) in frames.iter().enumerate() {
            if let Some(frame) = frame {
                candidates[slot] = analytic_candidate(stream, p, kind, *frame);
            }
        }
        if let Some((record, end)) = select_analytic_candidate(layout, stream, candidates) {
            if let Some(record) = project(record) {
                out.push(record);
            }
            p = end;
        } else if let Some(end) = frames.iter().flatten().map(|frame| frame.end()).max() {
            // A complete structural frame owns its bytes even when its analytic
            // payload fails validation. Do not rescan those bytes as another
            // carrier; an unresolved or ambiguous frame is skipped atomically.
            p = end;
        } else {
            p += 1;
        }
    }
    out
}

fn is_analytic_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Point
            | NodeKind::Line
            | NodeKind::Circle
            | NodeKind::Ellipse
            | NodeKind::Plane
            | NodeKind::Cylinder
            | NodeKind::Cone
            | NodeKind::Sphere
            | NodeKind::Torus
    )
}

struct AnalyticCandidate {
    frame: FixedRecordFrame,
    record: AnalyticRecord,
}

fn analytic_candidate(
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
    frame: FixedRecordFrame,
) -> Option<AnalyticCandidate> {
    let record_bytes = stream.get(pos..frame.end())?;
    let record = match kind {
        NodeKind::Point => {
            let mut at = pos + 8 + frame.shift();
            skip_sequence_at(stream, &mut at, 4)?;
            let xyz = vec3_be_at(stream, at)?;
            let position = mm_position(xyz)?;
            AnalyticRecord::Point(position)
        }
        NodeKind::Plane
        | NodeKind::Cylinder
        | NodeKind::Cone
        | NodeKind::Sphere
        | NodeKind::Torus => {
            decode_surface_record(record_bytes, kind, frame.shift() + frame.payload_shift())
                .ok()
                .map(|(geometry, _)| AnalyticRecord::Surface(geometry))?
        }
        NodeKind::Line | NodeKind::Circle | NodeKind::Ellipse => {
            decode_curve_record(record_bytes, kind, frame.shift() + frame.payload_shift())
                .map(AnalyticRecord::Curve)?
        }
        _ => return None,
    };
    Some(AnalyticCandidate { frame, record })
}

fn select_analytic_candidate(
    layout: &dyn FixedLayout,
    stream: &[u8],
    candidates: [Option<AnalyticCandidate>; 2],
) -> Option<(AnalyticRecord, usize)> {
    match candidates {
        [Some(first), None] | [None, Some(first)] => Some((first.record, first.frame.end())),
        [Some(first), Some(second)] => {
            let first_boundary = fixed_record_boundary(layout, stream, first.frame.end());
            let second_boundary = fixed_record_boundary(layout, stream, second.frame.end());
            match (first_boundary, second_boundary) {
                (true, false) => Some((first.record, first.frame.end())),
                (false, true) => Some((second.record, second.frame.end())),
                _ => None,
            }
        }
        [None, None] => None,
    }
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

// --- Primitives and gates ---

const MILLIMETRES_PER_METRE: f64 = Magnification::MILLIMETERS_PER_METER.get();

/// Admit a metre position in millimetres. A scaled coordinate is finite only
/// when the metre coordinate is, so the one admission states both.
fn mm_position(v: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(
        v[0] * MILLIMETRES_PER_METRE,
        v[1] * MILLIMETRES_PER_METRE,
        v[2] * MILLIMETRES_PER_METRE,
    ))
}

#[cfg(test)]
mod tests;
