// SPDX-License-Identifier: Apache-2.0
//! In-place value patches of retained Parasolid streams.
//!
//! Every patch keeps the stream's storage shape: it overwrites coordinate,
//! scalar, pole, and knot values and leaves record framing, counts, and
//! references unchanged.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::xt::emitted::spline as emitted;
use cadmpeg_parasolid::xt::encode::metres;
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::{Graph, Node};

/// Overwrite the big-endian values of `bytes` from byte `at` with `values`.
/// False where they leave `bytes`.
fn write_values(bytes: &mut [u8], at: usize, values: &[f64]) -> bool {
    let Some(slots) = values
        .len()
        .checked_mul(8)
        .and_then(|size| at.checked_add(size))
        .and_then(|end| bytes.get_mut(at..end))
    else {
        return false;
    };
    for (slot, value) in slots.chunks_exact_mut(8).zip(values) {
        slot.copy_from_slice(&value.to_be_bytes());
    }
    true
}

/// Overwrite the trailing value fields of the record that ends at byte `end`
/// with `values`. False where they leave `bytes`.
pub(crate) fn write_trailing_values(bytes: &mut [u8], end: usize, values: &[f64]) -> bool {
    values
        .len()
        .checked_mul(8)
        .and_then(|size| end.checked_sub(size))
        .is_some_and(|at| write_values(bytes, at, values))
}

/// Replace the position at byte `xyz_at` of `stream` with `new`, where the
/// stored one reads as `old`. A stored length is `scale` times a length of
/// `old` and `new`.
pub(crate) fn patch_point_values(
    stream: &mut [u8],
    xyz_at: usize,
    old: Point3,
    new: Point3,
    scale: f64,
) -> bool {
    let read = |slot: usize| Some(View::f64_be_at(stream, xyz_at + slot * 8)? * scale.recip());
    [old.x, old.y, old.z]
        .into_iter()
        .enumerate()
        .all(|(slot, old)| read(slot) == Some(old))
        && write_values(
            stream,
            xyz_at,
            &[new.x, new.y, new.z].map(|value| metres(value, scale)),
        )
}

/// Patches of the nodes of one complete inflated stream, addressed by node
/// index.
pub(crate) struct StreamPatch<'a> {
    stream: &'a mut [u8],
    graph: Graph,
}

impl<'a> StreamPatch<'a> {
    pub(crate) fn new(stream: &'a mut [u8]) -> Self {
        let graph = Graph::parse(stream, &ParasolidFixedLayout);
        Self { stream, graph }
    }

    /// Replace the position of POINT node `xmt`.
    pub(crate) fn point(&mut self, xmt: u32, xyz_m: [f64; 3]) -> bool {
        self.graph
            .get(NodeKind::Point, xmt)
            .and_then(Node::point_coordinate_offset)
            .is_some_and(|at| write_values(self.stream, at, &xyz_m))
    }

    /// The geometry of analytic curve node `xmt` as the stream stated it
    /// before the first patch.
    pub(crate) fn curve(&self, xmt: u32) -> Option<CurveGeometry> {
        self.graph
            .nodes()
            .filter(|node| node.xmt() == xmt)
            .find_map(Node::curve_geometry)
    }

    /// Replace the trailing value fields of analytic curve node `xmt` with
    /// `values`.
    pub(crate) fn curve_values(&mut self, xmt: u32, values: &[f64]) -> bool {
        self.graph
            .nodes()
            .find(|node| node.xmt() == xmt && node.curve_geometry().is_some())
            .is_some_and(|node| write_trailing_values(self.stream, node.end(), values))
    }

    /// Patch NURBS curve node `xmt` to `new` without changing its storage
    /// shape. `new` is in model millimetres.
    ///
    /// # Errors
    ///
    /// Propagates an offset overflow of the wrapper record.
    pub(crate) fn nurbs(&mut self, xmt: u32, new: &NurbsCurve) -> Result<bool, CodecError> {
        let parsed = cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
            &ParasolidFixedLayout,
            self.stream,
            &self.graph,
        );
        let Some(curve) = parsed.curves.iter().find(|curve| {
            self.graph
                .at_pos(curve.pos)
                .is_some_and(|node| node.xmt() == xmt)
        }) else {
            return Ok(false);
        };
        let Some(SolvedCurveGeometry::Nurbs(old)) = curve.geometry.solved() else {
            return Ok(false);
        };
        Ok(patch_nurbs_curve(self.stream, curve.pos, old, new, 0.001)?.is_some())
    }
}

/// Apply the shared retained-array writes.
fn apply_writes(bytes: &mut [u8], writes: &[emitted::ArrayWrite]) -> bool {
    writes
        .iter()
        .all(|write| write_values(bytes, write.start, &write.values))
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

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Point3;

    use super::patch_point_values;

    /// 0.9 mm times 0.001 is not the double 0.0009 that reads as 0.9 mm.
    #[test]
    fn a_stored_point_is_replaced_where_it_reads_as_the_old_one() {
        let stored = [0.0009_f64, 0.0, -0.25];
        let mut stream = [0xaa_u8; 32];
        for (slot, value) in stream[4..28].chunks_exact_mut(8).zip(stored) {
            slot.copy_from_slice(&value.to_be_bytes());
        }
        let old = Point3::new(0.9, 0.0, -250.0);
        assert_ne!((old.x * 0.001).to_bits(), stored[0].to_bits());
        let new = Point3::new(1.0, 2.0, 3.0);
        assert!(!patch_point_values(&mut stream, 4, new, old, 0.001));
        assert!(patch_point_values(&mut stream, 4, old, new, 0.001));
        assert_eq!(stream[4..12], 0.001_f64.to_be_bytes());
        assert_eq!(stream[..4], [0xaa; 4]);
        assert_eq!(stream[28..], [0xaa; 4]);
        assert!(!patch_point_values(&mut stream, 12, old, new, 0.001));
    }
}
