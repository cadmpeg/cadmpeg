// SPDX-License-Identifier: Apache-2.0
//! Source-less edges whose retained ASM sense is reversed.

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, Sense};

use crate::test_support::native_fixture::{f3d_native, f3d_native_mut};
use crate::test_support::round_trip::{decode_full_smbh, into_source_less, write};
use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_cacheless_helix_curve_smbh;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::smbh_records::solved_records;
use crate::F3dCodec;

const EPS_EDGE_POINT_MM: f64 = 1.0e-9;

fn point_at(geometry: &CurveGeometry, parameter: f64) -> Point3 {
    curve_point_solved(
        EvaluationAdmission::Standard,
        geometry.solved().expect("a solved edge curve"),
        parameter,
    )
    .expect("the edge curve evaluates")
    .get()
}

/// The decoder states the curve of a reversed ASM edge on the edge's own
/// parameterization (asm.md §5, "Edge"). The writer writes the curve record
/// as its reverse, so the edge reads back on the same curve and range.
#[test]
fn a_retained_reversed_edge_writes_its_curve_reversed() {
    let cases = [
        (
            // The line runs far from the triangle's vertices, so the reader
            // keeps the written range rather than taking it for one that is
            // off along the line (f3d.md, line endpoint projection).
            "line",
            SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(1.0, 40.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ),
            [0.5, 3.0],
        ),
        (
            "circle",
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(4.0, -2.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    6.5,
                )
                .unwrap(),
            ),
            [0.25, 1.75],
        ),
        (
            "nurbs",
            SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(3.0, 4.0, 0.0),
                        Point3::new(8.0, 1.0, 0.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            ),
            [0.2, 0.9],
        ),
    ];
    for (name, geometry, range) in cases {
        let mut source_less = into_source_less(decode_full_smbh(&synthetic_geometry_smbh()));
        let curve = CurveId::mint(format!("generated:test:{name}#0")).unwrap();
        let expected = CurveGeometry::Solved(geometry);
        source_less.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: expected.clone(),
            source_object: None,
        });
        source_less.geometry.edges[0].carrier = EdgeCarrier::new(Some(curve), Some(range)).unwrap();
        let edge = source_less.geometry.edges[0].id.clone();
        {
            let mut native = f3d_native_mut(&mut source_less);
            native
                .edge_continuities
                .iter_mut()
                .find(|metadata| metadata.edge == edge)
                .expect("generated edge continuity")
                .sense = Sense::Reversed;
        }

        let mut encoded = Vec::new();
        F3dCodec
            .plan(EncodeInput::new(&source_less, None))
            .and_then(|plan| plan.write_to(&mut encoded))
            .expect(name);
        let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
        let geometry = &round_trip.ir().geometry;
        let written = &geometry.edges[0];
        let carrier = geometry
            .curves
            .iter()
            .find(|candidate| Some(&candidate.id) == written.curve())
            .expect(name);
        let [start, end] = written.param_range().expect(name).get();
        for (stated, read) in [
            (range[0], start),
            (f64::midpoint(range[0], range[1]), f64::midpoint(start, end)),
            (range[1], end),
        ] {
            let stated = point_at(&expected, stated);
            let read = point_at(&carrier.geometry, read);
            assert!(
                stated.distance(read) < EPS_EDGE_POINT_MM,
                "{name}: {stated:?} != {read:?}"
            );
        }
        assert_eq!(
            f3d_native(round_trip.ir()).edge_continuities[0].sense,
            Sense::Reversed,
            "{name}"
        );
    }
}

/// A helix without a solved cache is written and read back by the same rule
/// (asm.md §5, "Edge"): the curve record of a reversed edge is the reverse of
/// the neutral helix.
#[test]
fn a_retained_reversed_edge_writes_its_cacheless_helix_reversed() {
    let mut source_less = into_source_less(decode_full_smbh(
        &synthetic_geometry_with_cacheless_helix_curve_smbh(),
    ));
    let expected = source_less.geometry.procedural_curves[0]
        .definition()
        .clone();
    let helix = source_less
        .geometry
        .procedural_curve_owner(&source_less.geometry.procedural_curves[0].id)
        .expect("the helix has its curve")
        .clone();
    let edge = source_less
        .geometry
        .edges
        .iter()
        .find(|edge| edge.curve() == Some(&helix))
        .expect("an edge lies on the helix")
        .id
        .clone();
    f3d_native_mut(&mut source_less)
        .edge_continuities
        .iter_mut()
        .find(|metadata| metadata.edge == edge)
        .expect("generated edge continuity")
        .sense = Sense::Reversed;

    let encoded = write(&source_less, "a reversed edge on a helix");
    let mut smbh = Vec::new();
    std::io::Read::read_to_end(
        &mut zip::ZipArchive::new(std::io::Cursor::new(&encoded))
            .expect("the output is an archive")
            .by_name("FusionAssetName[Active]/Breps.BlobParts/BREP.generated.smbh")
            .expect("the output holds a B-rep"),
        &mut smbh,
    )
    .expect("the B-rep reads");
    let record = solved_records(&smbh)
        .into_iter()
        .find(|record| record.head() == "intcurve")
        .expect("the helix record");
    assert!(matches!(
        record.chunk(3),
        Some(cadmpeg_asm::sab::Token::True)
    ));
    let read = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(
        read.ir().geometry.procedural_curves[0].definition(),
        &expected
    );
    assert_eq!(
        f3d_native(read.ir()).edge_continuities[0].sense,
        Sense::Reversed
    );
}
