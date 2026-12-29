// SPDX-License-Identifier: Apache-2.0
//! In-place value patches of retained Parasolid streams.
//!
//! Every patch keeps the stream's storage shape: it overwrites coordinate,
//! scalar, pole, and knot values and leaves record framing, counts, and
//! references unchanged.

use crate::stored::IR_TO_NATIVE;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::xt::emitted::spline as emitted;
use cadmpeg_parasolid::xt::encode::metres;
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::{Graph, Node};
use std::collections::HashMap;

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

pub(crate) fn write_trailing_values(bytes: &mut [u8], end: usize, values: &[f64]) -> bool {
    values
        .len()
        .checked_mul(8)
        .and_then(|size| end.checked_sub(size))
        .is_some_and(|at| write_values(bytes, at, values))
}

pub(crate) fn patch_point_values(
    stream: &mut [u8],
    xyz_at: usize,
    old: Point3,
    new: Point3,
) -> bool {
    let read =
        |slot: usize| Some(View::f64_be_at(stream, xyz_at + slot * 8)? * IR_TO_NATIVE.recip());
    [old.x, old.y, old.z]
        .into_iter()
        .enumerate()
        .all(|(slot, old)| read(slot) == Some(old))
        && write_values(
            stream,
            xyz_at,
            &[new.x, new.y, new.z].map(|value| metres(value, IR_TO_NATIVE)),
        )
}

pub(crate) struct StreamPatch<'a> {
    stream: &'a mut [u8],
    graph: Graph,
    curves: HashMap<u32, (usize, CurveGeometry)>,
    nurbs: Option<HashMap<u32, Option<(usize, NurbsCurve)>>>,
}

impl<'a> StreamPatch<'a> {
    pub(crate) fn new(stream: &'a mut [u8]) -> Self {
        let graph = Graph::parse(stream, &ParasolidFixedLayout);
        let mut curves = HashMap::new();
        for node in graph.nodes() {
            if let Some(geometry) = node.curve_geometry() {
                curves.entry(node.xmt()).or_insert((node.end(), geometry));
            }
        }
        Self {
            stream,
            graph,
            curves,
            nurbs: None,
        }
    }

    pub(crate) fn point(&mut self, xmt: u32, old: Point3, new: Point3) -> bool {
        self.graph
            .get(NodeKind::Point, xmt)
            .and_then(Node::point_coordinate_offset)
            .is_some_and(|at| patch_point_values(self.stream, at, old, new))
    }

    pub(crate) fn curve(&self, xmt: u32) -> Option<&CurveGeometry> {
        self.curves.get(&xmt).map(|(_, geometry)| geometry)
    }

    pub(crate) fn curve_values(&mut self, xmt: u32, old: &CurveGeometry, values: &[f64]) -> bool {
        self.curves
            .get(&xmt)
            .filter(|(_, stored)| stored == old)
            .is_some_and(|&(end, _)| write_trailing_values(self.stream, end, values))
    }

    /// Patch NURBS curve node `xmt` to `new` without changing its storage
    /// shape. `new` is in model millimetres.
    ///
    /// # Errors
    ///
    /// Propagates an offset overflow of the wrapper record.
    pub(crate) fn nurbs(&mut self, xmt: u32, new: &NurbsCurve) -> Result<bool, CodecError> {
        let nurbs = self.nurbs.get_or_insert_with(|| {
            let mut by_xmt = HashMap::new();
            for curve in cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
                &ParasolidFixedLayout,
                self.stream,
                &self.graph,
            )
            .curves
            {
                let Some(xmt) = self.graph.at_pos(curve.pos).map(|node| node.xmt()) else {
                    continue;
                };
                let entry = curve.geometry.solved().and_then(|solved| match solved {
                    SolvedCurveGeometry::Nurbs(old) => Some((curve.pos, old.clone())),
                    _ => None,
                });
                by_xmt.entry(xmt).or_insert(entry);
            }
            by_xmt
        });
        let Some(Some((pos, old))) = nurbs.get_mut(&xmt) else {
            return Ok(false);
        };
        let patched = patch_nurbs(self.stream, *pos, |bytes, offset| {
            emitted::curve_patch_plan(bytes, offset, old, new, IR_TO_NATIVE)
        })?
        .is_some();
        if patched {
            *old = new.clone();
        }
        Ok(patched)
    }
}

fn apply_writes(bytes: &mut [u8], writes: &[emitted::ArrayWrite]) -> bool {
    writes
        .iter()
        .all(|write| write_values(bytes, write.start, &write.values))
}

pub(crate) fn patch_nurbs(
    bytes: &mut [u8],
    wrapper_offset: usize,
    plan: impl FnOnce(&[u8], usize) -> Option<Vec<emitted::ArrayWrite>>,
) -> Result<Option<()>, CodecError> {
    wrapper_offset
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("Parasolid patch wrapper offset overflow"))?;
    let Some(writes) = plan(bytes, wrapper_offset) else {
        return Ok(None);
    };
    Ok(apply_writes(bytes, &writes).then_some(()))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Point3;

    use super::{patch_point_values, StreamPatch};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

    #[test]
    fn stream_patch_refuses_unexpected_old_point_and_curve_values() {
        let mut nodes = XtNodes::new();
        nodes.point(60, [0.0, 0.0, 0.0]);
        nodes.circle(70, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.5);
        let mut stream = crate::test_support::parasolid::parasolid_with_body(
            "feature input sketch",
            crate::test_support::parasolid::BODY_SCHEMA,
            &nodes.stream_body(),
        );
        let before = stream.clone();
        let mut patch = StreamPatch::new(&mut stream);
        assert!(!patch.point(60, Point3::new(1.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)));
        let stored_circle = patch.curve(70).unwrap().clone();
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = stored_circle.clone()
        else {
            panic!("expected circle");
        };
        let wrong_circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::new(
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).unwrap(),
                *circle.frame(),
                circle.radius(),
            ),
        ));
        assert!(!patch.curve_values(70, &wrong_circle, &[0.0; 10]));
        assert_eq!(stream, before);
        assert!(StreamPatch::new(&mut stream).point(
            60,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(250.0, 0.0, 0.0),
        ));
        assert_ne!(stream, before);
    }

    #[test]
    fn stream_patch_nurbs_keeps_first_curve_for_repeated_xmt_id() {
        let mut nodes = XtNodes::new();
        nodes.nurbs_curve(
            70,
            71,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
        nodes.nurbs_curve(
            70,
            75,
            2,
            &[[2.0, 0.0, 0.0], [2.5, 0.0, 0.0], [3.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
        let mut stream = crate::test_support::parasolid::parasolid_with_body(
            "feature input sketch",
            crate::test_support::parasolid::BODY_SCHEMA,
            &nodes.stream_body(),
        );
        let first_pole = 0.5_f64.to_be_bytes();
        let second_pole = 2.5_f64.to_be_bytes();
        let first_at = stream
            .windows(8)
            .position(|window| window == first_pole)
            .expect("first curve pole");
        let second_at = stream
            .windows(8)
            .position(|window| window == second_pole)
            .expect("second curve pole");
        let updated = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles::Polynomial {
                points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(600.0, 0.0, 0.0),
                    Point3::new(1000.0, 0.0, 0.0),
                ],
            },
            false,
        )
        .unwrap();
        let mut patch = StreamPatch::new(&mut stream);
        assert!(patch.nurbs(70, &updated).unwrap());
        assert_eq!(&stream[first_at..first_at + 8], &0.6_f64.to_be_bytes());
        assert_eq!(&stream[second_at..second_at + 8], &second_pole);
    }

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
        assert!(!patch_point_values(&mut stream, 4, new, old));
        assert!(patch_point_values(&mut stream, 4, old, new));
        assert_eq!(stream[4..12], 0.001_f64.to_be_bytes());
        assert_eq!(stream[..4], [0xaa; 4]);
        assert_eq!(stream[28..], [0xaa; 4]);
        assert!(!patch_point_values(&mut stream, 12, old, new));
    }
}
