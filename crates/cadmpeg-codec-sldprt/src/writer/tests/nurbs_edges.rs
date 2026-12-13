// SPDX-License-Identifier: Apache-2.0
//! NURBS edge curves through the B-rep writer and back through the reader.

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::CadIr;

use crate::test_support::container::sldprt_with_body;
use crate::SldprtCodec;

fn decode_file(file: Vec<u8>) -> CadIr {
    SldprtCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

fn decode(body: &[u8]) -> CadIr {
    decode_file(sldprt_with_body(body))
}

/// The written transmit stream of `ir` without its pcurves, read back from
/// a partition block.
fn round_trip(ir: &CadIr) -> CadIr {
    let mut ir = ir.clone();
    ir.geometry.pcurves.clear();
    for coedge in &mut ir.geometry.coedges {
        coedge.pcurves.clear();
    }
    let ir = &ir;
    let stream = cadmpeg_parasolid::xt::encode::write_transmit_stream(
        ir,
        &crate::writer::emitter_profile(
            cadmpeg_parasolid::xt::encode::SchemaDiscriminant::SchSw33103,
            0.001,
        ),
    )
    .unwrap();
    let mut native = crate::test_support::container::outer_header();
    native.extend(crate::test_support::container::make_block(
        0x20,
        "Contents/Config-0-Partition",
        &stream,
    ));
    decode_file(native)
}

/// The triangle with its NURBS edge and curve both turned around, so that
/// the edge's one coedge runs against it while the loop is unchanged, and
/// each vertex of that edge moved `gap` mm off the curve's end.
fn reversed_nurbs_edge(gap: f64) -> CadIr {
    use cadmpeg_ir::topology::EdgeEnds;
    let mut ir = decode(&crate::test_support::parasolid::nurbs_triangle_body());
    let index = ir
        .geometry
        .edges
        .iter()
        .position(|edge| {
            edge.curve().is_some_and(|curve| {
                ir.geometry.curves.iter().any(|row| {
                    &row.id == curve
                        && matches!(row.geometry.solved(), Some(SolvedCurveGeometry::Nurbs(_)))
                })
            })
        })
        .unwrap();
    let edge = &mut ir.geometry.edges[index];
    let ends = edge.ends.clone().unwrap();
    edge.ends = Some(EdgeEnds::new(ends.end.clone(), ends.start.clone()));
    let (id, curve) = (edge.id.clone(), edge.curve().cloned().unwrap());
    for coedge in &mut ir.geometry.coedges {
        if coedge.edge == id {
            coedge.sense = match coedge.sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
    for row in &mut ir.geometry.curves {
        if row.id == curve {
            let Some(SolvedCurveGeometry::Nurbs(nurbs)) = row.geometry.solved() else {
                panic!("the triangle's curve is a NURBS curve");
            };
            let mut turned = nurbs.clone();
            turned.reverse_parameterization();
            row.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(turned));
        }
    }
    let moved = [ends.start, ends.end]
        .iter()
        .map(|vertex| {
            ir.geometry
                .vertices
                .iter()
                .find(|row| &row.id == vertex)
                .unwrap()
                .point
                .clone()
        })
        .collect::<Vec<_>>();
    for point in &mut ir.geometry.points {
        if moved.contains(&point.id) {
            let p = point.position().get();
            let off = cadmpeg_ir::math::Point3::new(p.x + 0.6 * gap, p.y, p.z + 0.8 * gap);
            point.set_position(cadmpeg_ir::units::FinitePoint3::new(off).unwrap());
        }
    }
    ir
}

/// The reader orders a NURBS edge stored against its curve by its vertices'
/// places on the curve, within the stream's linear resolution. Vertices
/// `1e-3` mm off the curve's ends are within the document's coincidence
/// allowance but not that resolution, so only a curve that runs along the
/// stored edge keeps the edge's direction.
#[test]
fn a_nurbs_edge_against_its_coedges_reads_back_along_its_curve() {
    let ir = reversed_nurbs_edge(1.0e-3);
    let source = cadmpeg_ir::validate_neutral(&ir).unwrap();
    assert!(
        !format!("{:?}", source.findings).contains("runs against its curve"),
        "{:?}",
        source.findings
    );
    let decoded = round_trip(&ir);
    let kinds = decoded
        .geometry
        .curves
        .iter()
        .map(|curve| {
            format!("{:?}", curve.geometry)
                .chars()
                .take(40)
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert!(
        kinds.iter().any(|kind| kind.contains("Nurbs")),
        "{} edges, curves {kinds:#?}",
        decoded.geometry.edges.len()
    );
    let report = cadmpeg_ir::validate_neutral(&decoded).unwrap();
    let findings = format!("{:?}", report.findings);
    assert!(!findings.contains("runs against its curve"), "{findings}");
}

/// A closed edge on a periodic NURBS curve writes the curve's periodic
/// logical, and the reader states the curve periodic.
#[test]
fn a_periodic_nurbs_edge_curve_reads_back_periodic() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;
    let mut ir = decode(&crate::test_support::parasolid::closed_cylinder_body());
    let curve = ir.geometry.edges[0].curve().cloned().unwrap();
    // The square through the circle's quarter points closes at the edge
    // vertex `(-1000, 0, 0)`.
    let points = [
        Point3::new(-1000.0, 0.0, 0.0),
        Point3::new(0.0, -1000.0, 0.0),
        Point3::new(1000.0, 0.0, 0.0),
        Point3::new(0.0, 1000.0, 0.0),
        Point3::new(-1000.0, 0.0, 0.0),
    ];
    let periodic = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        points.to_vec(),
        None,
        true,
    )
    .unwrap();
    for row in &mut ir.geometry.curves {
        if row.id == curve {
            row.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(periodic.clone()));
        }
    }
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve));
    let decoded = round_trip(&ir);
    assert!(
        decoded.geometry.curves.iter().any(|row| matches!(
            row.geometry.solved(),
            Some(SolvedCurveGeometry::Nurbs(nurbs)) if nurbs.periodic()
        )),
        "{:?}",
        decoded.geometry.curves
    );
}
