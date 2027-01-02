// SPDX-License-Identifier: Apache-2.0
//! In-place value patches of retained Parasolid streams.
//!
//! Every patch keeps the stream's storage shape: it overwrites coordinate,
//! scalar, pole, and knot values and leaves record framing, counts, and
//! references unchanged.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
        .and_then(|size| cadmpeg_core::bytes::slot_mut(bytes, at, size).ok())
    else {
        return false;
    };
    for (slot, value) in slots.chunks_exact_mut(8).zip(values) {
        slot.copy_from_slice(&value.to_be_bytes());
    }
    true
}

fn bytes_fit(bytes: &[u8], start: usize, len: usize) -> bool {
    start.checked_add(len).is_some_and(|end| end <= bytes.len())
}

pub(crate) fn trailing_values_write(
    bytes: &[u8],
    end: usize,
    values: Vec<f64>,
) -> Option<emitted::ArrayWrite> {
    let size = values.len().checked_mul(8)?;
    let start = end.checked_sub(size)?;
    bytes_fit(bytes, start, size).then_some(emitted::ArrayWrite { start, values })
}

pub(crate) fn write_trailing_values(bytes: &mut [u8], end: usize, values: &[f64]) -> bool {
    trailing_values_write(bytes, end, values.to_vec())
        .is_some_and(|write| write_values(bytes, write.start, &write.values))
}

/// Length tolerance (in model millimetres) shared by sketch write-back and
/// Parasolid stream patching when matching stored points, radii, and lifted
/// frames against values computed in floating point.
pub(crate) const EPS_SKETCH_WRITE_GEOMETRY: f64 = 1.0e-9;

/// True when `a` and `b` lie within [`EPS_SKETCH_WRITE_GEOMETRY`] millimetres.
pub(crate) fn same_point(a: Point3, b: Point3) -> bool {
    Point3::distance(a, b) <= EPS_SKETCH_WRITE_GEOMETRY
}

fn same_frame(
    a: &cadmpeg_ir::scalar::OrthonormalFrame3,
    b: &cadmpeg_ir::scalar::OrthonormalFrame3,
) -> bool {
    let same_dir = |u: &cadmpeg_ir::scalar::UnitVector3, v: &cadmpeg_ir::scalar::UnitVector3| {
        let (u, v) = (u.as_raw(), v.as_raw());
        Point3::distance(Point3::new(u.x, u.y, u.z), Point3::new(v.x, v.y, v.z))
            <= EPS_SKETCH_WRITE_GEOMETRY
    };
    same_dir(a.axis(), b.axis()) && same_dir(a.reference(), b.reference())
}

fn same_curve(stored: &CurveGeometry, old: &CurveGeometry) -> bool {
    match (stored, old) {
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(a)),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(b)),
        ) => {
            same_point(a.center().get(), b.center().get())
                && (a.radius().get() - b.radius().get()).abs() <= EPS_SKETCH_WRITE_GEOMETRY
                && same_frame(a.frame(), b.frame())
        }
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(a)),
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(b)),
        ) => {
            same_point(a.center().get(), b.center().get())
                && (a.major_radius().get() - b.major_radius().get()).abs()
                    <= EPS_SKETCH_WRITE_GEOMETRY
                && (a.minor_radius().get() - b.minor_radius().get()).abs()
                    <= EPS_SKETCH_WRITE_GEOMETRY
                && same_frame(a.frame(), b.frame())
        }
        _ => stored == old,
    }
}

pub(crate) fn point_patch_write(
    stream: &[u8],
    xyz_at: usize,
    old: Point3,
    new: Point3,
) -> Option<emitted::ArrayWrite> {
    let read = |slot: usize| {
        let byte_offset = slot
            .checked_mul(8_usize)
            .and_then(|offset| xyz_at.checked_add(offset))?;
        Some(View::f64_be_at(stream, byte_offset)? * IR_TO_NATIVE.recip())
    };
    let ((x, y), z) = read(0).zip(read(1)).zip(read(2))?;
    if !same_point(Point3::new(x, y, z), old) || !bytes_fit(stream, xyz_at, 24) {
        return None;
    }
    Some(emitted::ArrayWrite {
        start: xyz_at,
        values: vec![
            metres(new.x, IR_TO_NATIVE),
            metres(new.y, IR_TO_NATIVE),
            metres(new.z, IR_TO_NATIVE),
        ],
    })
}

pub(crate) fn patch_point_values(
    stream: &mut [u8],
    xyz_at: usize,
    old: Point3,
    new: Point3,
) -> bool {
    point_patch_write(stream, xyz_at, old, new)
        .is_some_and(|write| write_values(stream, write.start, &write.values))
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
            .filter(|(_, stored)| same_curve(stored, old))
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
                let Some(xmt) = self.graph.at_pos(curve.pos).map(Node::xmt) else {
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
        let Some(wrapper) = self.graph.at_pos(*pos) else {
            return Ok(false);
        };
        let Some(writes) = plan_nurbs_writes(self.stream, wrapper, |bytes, offset| {
            emitted::curve_patch_plan(bytes, offset, old, new, IR_TO_NATIVE)
        })?
        else {
            return Ok(false);
        };
        let patched = apply_writes(self.stream, &writes);
        if patched {
            *old = new.clone();
        }
        Ok(patched)
    }
}

pub(crate) fn apply_writes(bytes: &mut [u8], writes: &[emitted::ArrayWrite]) -> bool {
    writes
        .iter()
        .all(|write| write_values(bytes, write.start, &write.values))
}

pub(crate) fn plan_nurbs_writes(
    bytes: &[u8],
    wrapper: &Node,
    plan: impl FnOnce(&[u8], usize) -> Option<Vec<emitted::ArrayWrite>>,
) -> Result<Option<Vec<emitted::ArrayWrite>>, CodecError> {
    let wrapper_offset = wrapper.pos();
    wrapper_offset
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("Parasolid patch wrapper offset overflow"))?;
    let Some(writes) = plan(bytes, wrapper_offset) else {
        return Ok(None);
    };
    let fits = writes.iter().all(|write| {
        write
            .values
            .len()
            .checked_mul(8)
            .is_some_and(|len| bytes_fit(bytes, write.start, len))
    });
    Ok(fits.then_some(writes))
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
    fn stream_patch_nurbs_refuses_duplicate_b_curve_id_and_patches_unique_id() {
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

        // Duplicate (BCurve, 70) nodes are poisoned by Graph::select_unique_candidates,
        // so neither is admitted and patching must refuse without changing the stream.
        let mut duplicate_nodes = XtNodes::new();
        duplicate_nodes.nurbs_curve(
            70,
            71,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
        duplicate_nodes.nurbs_curve(
            70,
            75,
            2,
            &[[2.0, 0.0, 0.0], [2.5, 0.0, 0.0], [3.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
        let mut duplicate_stream = crate::test_support::parasolid::parasolid_with_body(
            "feature input sketch",
            crate::test_support::parasolid::BODY_SCHEMA,
            &duplicate_nodes.stream_body(),
        );
        let before = duplicate_stream.clone();
        assert!(!StreamPatch::new(&mut duplicate_stream)
            .nurbs(70, &updated)
            .unwrap());
        assert_eq!(duplicate_stream, before);

        // A unique (BCurve, 70) node is patched in place.
        let mut unique_nodes = XtNodes::new();
        unique_nodes.nurbs_curve(
            70,
            71,
            2,
            &[[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[3, 3],
        );
        let mut unique_stream = crate::test_support::parasolid::parasolid_with_body(
            "feature input sketch",
            crate::test_support::parasolid::BODY_SCHEMA,
            &unique_nodes.stream_body(),
        );
        let old_pole = 0.5_f64.to_be_bytes();
        let pole_at = unique_stream
            .windows(8)
            .position(|window| window == old_pole)
            .expect("curve pole");
        assert!(StreamPatch::new(&mut unique_stream)
            .nurbs(70, &updated)
            .unwrap());
        assert_eq!(&unique_stream[pole_at..pole_at + 8], &0.6_f64.to_be_bytes());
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
        let slightly_off = Point3::new(0.9, 1.0e-6, -250.0);
        assert!(!patch_point_values(&mut stream, 4, slightly_off, new));
        let rounded_old = Point3::new(0.9, 1.0e-12, -250.0);
        assert!(patch_point_values(&mut stream, 4, rounded_old, new));
        assert_eq!(stream[4..12], 0.001_f64.to_be_bytes());
        assert_eq!(stream[..4], [0xaa; 4]);
        assert_eq!(stream[28..], [0xaa; 4]);
        assert!(!patch_point_values(&mut stream, 12, old, new));
    }
}
