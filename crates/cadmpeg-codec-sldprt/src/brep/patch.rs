// SPDX-License-Identifier: Apache-2.0
//! In-place value patches of retained Parasolid streams.
//!
//! Every patch keeps the stream's storage shape: it overwrites coordinate,
//! scalar, pole, and knot values and leaves record framing, counts, and
//! references unchanged. Lookups address nodes by node index through the
//! shared topology graph of the complete inflated stream.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_parasolid::xt::emitted::spline as emitted;
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;

fn graph(stream: &[u8]) -> Graph {
    Graph::parse(stream, &ParasolidFixedLayout)
}

/// The big-endian bytes of one stored position, in slot order.
fn xyz_bytes(xyz_m: [f64; 3]) -> [u8; 24] {
    let mut bytes = [0; 24];
    for (slot, value) in bytes.chunks_exact_mut(8).zip(xyz_m) {
        slot.copy_from_slice(&value.to_be_bytes());
    }
    bytes
}

pub(crate) fn patch_point_values(
    buf: &mut [u8],
    xyz_at: usize,
    old_xyz_m: [f64; 3],
    new_xyz_m: [f64; 3],
) -> bool {
    let old_bytes = xyz_bytes(old_xyz_m);
    if buf.get(xyz_at..xyz_at + old_bytes.len()) != Some(old_bytes.as_slice()) {
        return false;
    }
    let new_bytes = xyz_bytes(new_xyz_m);
    let Some(bytes) = buf.get_mut(xyz_at..xyz_at + new_bytes.len()) else {
        return false;
    };
    bytes.copy_from_slice(&new_bytes);
    true
}

/// Replace the position of POINT node `xmt` in `stream`.
pub(crate) fn patch_point(stream: &mut [u8], xmt: u32, xyz_m: [f64; 3]) -> bool {
    let Some(at) = graph(stream)
        .get(NodeKind::Point, xmt)
        .and_then(cadmpeg_parasolid::xt::topology::Node::point_coordinate_offset)
    else {
        return false;
    };
    let new_bytes = xyz_bytes(xyz_m);
    let Some(bytes) = stream.get_mut(at..at + new_bytes.len()) else {
        return false;
    };
    bytes.copy_from_slice(&new_bytes);
    true
}

/// The geometry of analytic curve node `xmt` in `stream`.
pub(crate) fn curve_by_xmt(stream: &[u8], xmt: u32) -> Option<CurveGeometry> {
    graph(stream)
        .nodes()
        .filter(|node| node.xmt() == xmt)
        .find_map(cadmpeg_parasolid::xt::topology::Node::curve_geometry)
}

/// Replace the trailing value fields of analytic curve node `xmt` in
/// `stream` with `values`.
pub(crate) fn patch_curve_values(stream: &mut [u8], xmt: u32, values: &[f64]) -> bool {
    let graph = graph(stream);
    let Some(node) = graph
        .nodes()
        .find(|node| node.xmt() == xmt && node.curve_geometry().is_some())
    else {
        return false;
    };
    let Some(start) = values
        .len()
        .checked_mul(8)
        .and_then(|size| node.end().checked_sub(size))
    else {
        return false;
    };
    let Some(bytes) = stream.get_mut(start..node.end()) else {
        return false;
    };
    for (slot, value) in bytes.chunks_exact_mut(8).zip(values) {
        slot.copy_from_slice(&value.to_be_bytes());
    }
    true
}

/// Patch NURBS curve node `xmt` in `stream` to `new` without changing its
/// storage shape. `new` is in model millimetres.
///
/// # Errors
///
/// Propagates an offset overflow of the wrapper record.
pub(crate) fn patch_nurbs_by_xmt(
    stream: &mut [u8],
    xmt: u32,
    new: &NurbsCurve,
) -> Result<bool, CodecError> {
    let graph = graph(stream);
    let parsed = cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
        &ParasolidFixedLayout,
        stream,
        &graph,
    );
    let Some(curve) = parsed.curves.iter().find(|curve| {
        graph
            .at_pos(curve.pos)
            .is_some_and(|node| node.xmt() == xmt)
    }) else {
        return Ok(false);
    };
    let Some(SolvedCurveGeometry::Nurbs(old)) = curve.geometry.solved() else {
        return Ok(false);
    };
    let (pos, old) = (curve.pos, old.clone());
    Ok(patch_nurbs_curve(stream, pos, &old, new, 0.001)?.is_some())
}

/// Apply the shared retained-array writes.
fn apply_writes(bytes: &mut [u8], writes: &[emitted::ArrayWrite]) -> bool {
    for write in writes {
        let Some(length) = write.values.len().checked_mul(8) else {
            return false;
        };
        let Some(end) = write.start.checked_add(length) else {
            return false;
        };
        let Some(slots) = bytes.get_mut(write.start..end) else {
            return false;
        };
        for (slot, value) in slots.chunks_exact_mut(8).zip(&write.values) {
            slot.copy_from_slice(&value.to_be_bytes());
        }
    }
    true
}

/// Patch retained curve pole and knot arrays without changing their storage shape.
pub(crate) fn patch_nurbs_curve(
    bytes: &mut [u8],
    wrapper_offset: usize,
    old: &NurbsCurve,
    new: &NurbsCurve,
    scale: f64,
) -> Result<Option<()>, CodecError> {
    wrapper_offset
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("Parasolid patch wrapper offset overflow"))?;
    let Some(writes) = emitted::curve_patch_plan(bytes, wrapper_offset, old, new, scale) else {
        return Ok(None);
    };
    Ok(apply_writes(bytes, &writes).then_some(()))
}

/// Patch retained surface pole and knot arrays without changing their storage shape.
pub(crate) fn patch_nurbs_surface(
    bytes: &mut [u8],
    wrapper_offset: usize,
    old: &NurbsSurface,
    new: &NurbsSurface,
    scale: f64,
) -> Result<Option<()>, CodecError> {
    wrapper_offset
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("Parasolid patch wrapper offset overflow"))?;
    let Some(writes) = emitted::surface_patch_plan(bytes, wrapper_offset, old, new, scale) else {
        return Ok(None);
    };
    Ok(apply_writes(bytes, &writes).then_some(()))
}
