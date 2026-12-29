// SPDX-License-Identifier: Apache-2.0

use super::super::trims::{validate_trim, TrimEnd};
use super::super::{WritableEdge, WritableEdgeCurve, WritableFaceSurface, WritablePcurve};
use cadmpeg_ir::{
    geometry::{
        nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes},
        pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs},
    },
    ids::{CurveId, EdgeId, PcurveId, VertexId},
    math::{Point2, Point3},
    topology::{Edge, EdgeCarrier},
};
use cadmpeg_test_support::model::unit_square_surface;
const EPS_FIT: f64 = 1e-6;

pub(super) fn nurbs_face(surface: &NurbsSurface) -> WritableFaceSurface<'_> {
    WritableFaceSurface::Nurbs {
        surface,
        pole_count: i32::try_from(surface.u_count() * surface.v_count())
            .expect("a small fixture net"),
    }
}

pub(super) fn exact_end(point: Point3) -> TrimEnd {
    TrimEnd { point, reach: 0.0 }
}

#[test]
fn numerical_audit_trim_domain_check_ignores_surface_knot_units() {
    let source = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:audit:vertex#1").unwrap(),
            VertexId::mint("test:audit:vertex#2").unwrap(),
        )),
        ..Edge::new(
            EdgeId::mint("test:audit:edge#1").unwrap(),
            EdgeCarrier::new(
                Some(CurveId::mint("test:audit:curve#1").unwrap()),
                Some([0., 1.]),
            )
            .unwrap(),
        )
    };
    for d in [1., 1e-16] {
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0., 0., d, d], false),
            NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                    vec![Point3::new(1., 0., 0.), Point3::new(1., 1., 0.)],
                ],
                None,
            ),
            false,
        )
        .unwrap();
        for x in [0.5, 2.] {
            let curve = NurbsCurve::from_lanes(
                1,
                vec![0., 0., 1., 1.],
                vec![Point3::new(x, 0., 0.), Point3::new(x, 1., 0.)],
                None,
                false,
            )
            .unwrap();
            let uv = vec![Point2::new(x * d, 0.), Point2::new(x * d, 1.)];
            let p = Pcurve {
                id: PcurveId::mint("test:audit:pcurve#1").unwrap(),
                geometry: PcurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::from_lanes(
                        1,
                        vec![0., 0., 1., 1.],
                        uv.clone(),
                        None,
                        false,
                    )
                    .unwrap(),
                },
                metadata: PcurveMetadata::general(
                    None,
                    Some(
                        cadmpeg_ir::scalar::FiniteVector::new([0., 1.])
                            .expect("finite fixture range"),
                    ),
                    Some(
                        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(EPS_FIT)
                            .expect("finite non-negative fixture tolerance"),
                    ),
                ),
            };
            let edge = WritableEdge {
                source: &source,
                start: 0,
                end: 1,
                domain: [
                    cadmpeg_ir::scalar::FiniteReal::ZERO,
                    cadmpeg_ir::scalar::FiniteReal::ONE,
                ],
                curve_id: "audit-line",
                curve: WritableEdgeCurve::Nurbs(&curve),
                uses: vec![],
            };
            let explicit = WritablePcurve {
                source: &p,
                payload: ([0; 16], vec![]),
                domain_extent_points: uv,
                domain: [0., 1.],
                reversed: false,
            };
            let ends = [Point3::new(x, 0., 0.), Point3::new(x, 1., 0.)].map(exact_end);
            assert_eq!(
                matches!(
                    validate_trim(
                        &cadmpeg_core::decode::test_support::service_decode_context(),
                        nurbs_face(&surface),
                        EPS_FIT,
                        &edge,
                        &std::cell::OnceCell::new(),
                        ends,
                        &explicit
                    ),
                    Ok(None)
                ),
                x == 0.5
            );
        }
    }
}

fn trim_error(geometry: PcurveGeometry) -> String {
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0., 0., 1., 1.],
        vec![Point3::new(0.5, 0., 0.), Point3::new(0.5, 1., 0.)],
        None,
        false,
    )
    .unwrap();
    trim_refusal(geometry, &curve, [0., 1.])
}

fn trim_refusal(geometry: PcurveGeometry, curve: &NurbsCurve, domain: [f64; 2]) -> String {
    trim_refusal_on(&unit_square_surface(), geometry, curve, domain)
}

fn trim_refusal_on(
    surface: &NurbsSurface,
    geometry: PcurveGeometry,
    curve: &NurbsCurve,
    domain: [f64; 2],
) -> String {
    trim_finding_on(surface, geometry, domain, curve, domain)
        .expect("the pcurve has no point in the surface domain")
}

fn trim_finding_on(
    surface: &NurbsSurface,
    geometry: PcurveGeometry,
    pcurve_domain: [f64; 2],
    curve: &NurbsCurve,
    edge_domain: [f64; 2],
) -> Option<String> {
    let source = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:overflow:vertex#1").unwrap(),
            VertexId::mint("test:overflow:vertex#2").unwrap(),
        )),
        ..Edge::new(
            EdgeId::mint("test:overflow:edge#1").unwrap(),
            EdgeCarrier::new(
                Some(CurveId::mint("test:overflow:curve#1").unwrap()),
                Some([0., 1.]),
            )
            .unwrap(),
        )
    };
    let domain_extent_points = match &geometry {
        PcurveGeometry::Nurbs { nurbs } => nurbs.pole_rows().raw_points(),
        _ => vec![Point2::new(0.5, 0.), Point2::new(0.5, 1.)],
    };
    let p = Pcurve {
        id: PcurveId::mint("test:overflow:pcurve#1").unwrap(),
        geometry,
        metadata: PcurveMetadata::default(),
    };
    let edge = WritableEdge {
        source: &source,
        start: 0,
        end: 1,
        domain: edge_domain.map(|end| cadmpeg_ir::scalar::FiniteReal::new(end).unwrap()),
        curve_id: "overflow-line",
        curve: WritableEdgeCurve::Nurbs(curve),
        uses: vec![],
    };
    let explicit = WritablePcurve {
        source: &p,
        payload: ([0; 16], vec![]),
        domain_extent_points,
        domain: pcurve_domain,
        reversed: false,
    };
    let ends = [
        Point3::new(0.5, edge_domain[0], 0.),
        Point3::new(0.5, edge_domain[1], 0.),
    ]
    .map(exact_end);
    validate_trim(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        nurbs_face(surface),
        EPS_FIT,
        &edge,
        &std::cell::OnceCell::new(),
        ends,
        &explicit,
    )
    .expect("the trim check completes")
}

/// The arch reaches u = 0.85 between its ends at u = 0.5, under a pole at u = 1.2.
#[test]
fn a_trim_inside_the_surface_may_have_a_pole_outside() {
    let knots = vec![0., 0., 0., 1., 1., 1.];
    let arch = [[0.5, 0.], [1.2, 0.5], [0.5, 1.]];
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            knots.clone(),
            arch.map(Point2::from).to_vec(),
            None,
            false,
        )
        .unwrap(),
    };
    let poles = arch.map(|[u, v]| Point3::new(u, v, 0.)).to_vec();
    let curve = NurbsCurve::from_lanes(2, knots, poles, None, false).unwrap();
    let finding = trim_finding_on(&unit_square_surface(), pcurve, [0., 1.], &curve, [0., 1.]);
    assert_eq!(finding, None);
}

fn vertical_line_at_max() -> PcurveGeometry {
    PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(f64::MAX, 0.),
            Point2::new(0., 1.),
        )
        .unwrap(),
    )
}

#[test]
fn a_trim_pcurve_whose_offset_point_overflows_leaves_the_surface_domain() {
    let error = trim_error(PcurveGeometry::Offset(
        cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(
            -f64::MAX,
            Box::new(vertical_line_at_max()),
        )
        .unwrap(),
    ));
    assert!(
        error.contains("pcurve test:overflow:pcurve#1 leaves its NURBS surface parameter domain"),
        "{error}"
    );
}

#[test]
fn a_trim_pcurve_whose_placed_point_overflows_leaves_the_surface_domain() {
    let error = trim_error(PcurveGeometry::Transformed(
        cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
            Box::new(vertical_line_at_max()),
            cadmpeg_ir::transform::Transform2::affine([[2., 0., 0.], [0., 1., 0.]]).unwrap(),
        )
        .unwrap(),
    ));
    assert!(
        error.contains("pcurve test:overflow:pcurve#1 leaves its NURBS surface parameter domain"),
        "{error}"
    );
}

#[test]
fn a_trim_edge_curve_whose_point_overflows_misses_its_pcurve() {
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0., 0., 1., 1.],
        vec![Point3::new(0.5, 0., 0.), Point3::new(0.5, 1.0e300, 0.)],
        Some(vec![1., -1. + 2f64.powi(-40)]),
        false,
    )
    .unwrap();
    let error = trim_refusal(
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.5, 0.),
                Point2::new(0., 1.),
            )
            .unwrap(),
        ),
        &curve,
        [0.5, 0.75],
    );
    let distance = error
        .rsplit(' ')
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .expect("the finding ends with the distance");
    assert!(
        error.contains("pcurve test:overflow:pcurve#1 misses edge curve overflow-line by")
            && distance >= 1.0e300,
        "{error}"
    );
}

#[test]
fn a_trim_surface_whose_point_overflows_misses_the_edge_by_the_distance_it_reached() {
    let weight = -1. + 2f64.powi(-40);
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false),
        NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                vec![Point3::new(1.0e300, 0., 0.), Point3::new(1.0e300, 1., 0.)],
            ],
            Some(vec![vec![1., 1.], vec![weight, weight]]),
        ),
        false,
    )
    .unwrap();
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0., 0., 1., 1.],
        vec![Point3::new(0.5, 0., 0.), Point3::new(0.5, 1., 0.)],
        None,
        false,
    )
    .unwrap();
    let error = trim_refusal_on(
        &surface,
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.5, 0.),
                Point2::new(0., 1.),
            )
            .unwrap(),
        ),
        &curve,
        [0., 1.],
    );
    assert!(
        error.contains("pcurve test:overflow:pcurve#1 misses edge curve overflow-line by inf"),
        "{error}"
    );
}

fn reparameterized_edge() -> NurbsCurve {
    NurbsCurve::from_lanes(
        2,
        vec![0., 0., 0., 1., 1., 1.],
        vec![
            Point3::new(0.5, 0., 0.),
            Point3::new(0.5, 0.1, 0.),
            Point3::new(0.5, 1., 0.),
        ],
        None,
        false,
    )
    .unwrap()
}

fn vertical_pcurve(offset: f64, domain: [f64; 2]) -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![domain[0], domain[0], domain[1], domain[1]],
            vec![
                Point2::new(0.5 + offset, domain[0]),
                Point2::new(0.5 + offset, domain[1]),
            ],
            None,
            false,
        )
        .unwrap(),
    }
}

#[test]
fn a_trim_along_its_edge_passes_where_the_edge_samples_miss_its_samples() {
    let finding = trim_finding_on(
        &unit_square_surface(),
        vertical_pcurve(0., [0., 1.]),
        [0., 1.],
        &reparameterized_edge(),
        [0., 1.],
    );
    assert_eq!(finding, None);
}

#[test]
fn a_trim_beside_its_edge_misses_it_by_the_distance_to_the_closest_edge_point() {
    let finding = trim_finding_on(
        &unit_square_surface(),
        vertical_pcurve(0.01, [0.03, 0.97]),
        [0.03, 0.97],
        &reparameterized_edge(),
        [0., 1.],
    )
    .expect("the pcurve runs beside its edge");
    let distance = finding
        .rsplit(' ')
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .expect("the finding ends with the distance");
    assert!(
        finding.starts_with("pcurve test:overflow:pcurve#1 misses edge curve overflow-line by")
            && (distance - 0.01).abs() < 1e-9,
        "{finding}"
    );
}

/// The trim check and the side of a singular trim admit the same distance from
/// the border of the surface.
#[test]
fn a_singular_trim_within_the_slack_of_the_domain_has_its_side() {
    let height = 1000.0;
    let surface = cadmpeg_test_support::model::bilinear_surface([0.0, height], 1.0);
    let ([low, high], _) =
        super::super::convert::nurbs_surface_domain(&surface).expect("a knot domain");
    assert_eq!([low, high], [0.0, height]);
    let geometry = vertical_line_at_max();
    let source = Pcurve {
        id: PcurveId::mint("test:audit:pcurve#side").unwrap(),
        geometry,
        metadata: PcurveMetadata::general(None, None, None),
    };
    for (offset, side) in [(1.0e-8, 5), (1.0e-6, 0)] {
        let trim = WritablePcurve {
            source: &source,
            payload: ([0; 16], vec![]),
            domain_extent_points: vec![
                Point2::new(height + offset, 0.0),
                Point2::new(height + offset, 1.0),
            ],
            domain: [0.0, 1.0],
            reversed: false,
        };
        assert_eq!(
            super::super::singular_trim_iso(nurbs_face(&surface), &trim),
            side,
            "{offset} outside"
        );
    }
}
