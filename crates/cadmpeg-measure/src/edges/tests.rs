// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::PI;

use cadmpeg_ir::geometry::analytic::EllipseCurve;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::BodyKind;

use super::measure_edge;
use crate::budget::{PassAllowance, WorkProfile};
use crate::cached_values::Placement;
use crate::canonical::curve::CurveChart;
use crate::context::{Eval, Work};
use crate::owners::Owners;
use crate::reason::{CaveatCode, UnavailableReason};
use crate::select::Selection;
use crate::test_support::builders::{measure, service_context, Builder};
use crate::value::Method;

type Measured = (super::Outcome<[f64; 2]>, Option<(f64, Method)>);

fn edges(ir: &cadmpeg_ir::CadIr) -> Vec<Measured> {
    let ctx = service_context();
    let owners = Owners::new(ir);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    ir.geometry
        .edges
        .iter()
        .map(|edge| {
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &index,
                work: &slice,
            };
            let geometry =
                measure_edge(&eval, &owners, edge, &Ok(Placement::identity()), Work::Row).unwrap();
            (
                geometry.interval.clone(),
                geometry
                    .length
                    .as_ref()
                    .ok()
                    .map(|length| (length.value, length.method)),
            )
        })
        .collect()
}

#[test]
fn a_closed_circle_without_a_range_spans_one_period_from_its_vertex() {
    let mut builder = Builder::new();
    let vertex = builder.vertex([0.0, 3.0, 0.0]);
    builder.circle(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        3.0,
        &vertex,
    );
    let ir = builder.finish(BodyKind::Wire);
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    let [t0, t1] = interval.unwrap();
    assert!((t0 - PI / 2.0).abs() < 1.0e-15);
    assert!((t1 - t0 - 2.0 * PI).abs() < 1.0e-15);
    let (value, method) = length.unwrap();
    assert!((value - 6.0 * PI).abs() < 1.0e-12);
    assert_eq!(method, Method::ClosedForm);
}

#[test]
fn a_single_vertex_edge_on_a_closed_non_periodic_curve_checks_the_vertex() {
    let mut builder = Builder::new();
    let vertex = builder.vertex([100.0, 0.0, 0.0]);
    builder.closed_polyline(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        &vertex,
    );
    let ir = builder.finish(BodyKind::Wire);
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    assert_eq!(
        interval.unwrap_err().reason,
        UnavailableReason::BoundaryEdgeRangeUnresolved
    );
    assert!(length.is_none());
}

#[test]
fn an_open_arc_without_a_range_runs_in_the_increasing_parameter_direction() {
    let mut builder = Builder::new();
    let start = builder.vertex([0.0, -1.0, 0.0]);
    let end = builder.vertex([0.0, 1.0, 0.0]);
    let arc = builder.circle(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
        &start,
    );
    let mut ir = builder.finish(BodyKind::Wire);
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == arc)
        .unwrap();
    edge.ends.as_mut().unwrap().end = end;
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    let [t0, t1] = interval.unwrap();
    assert!((t0 + PI / 2.0).abs() < 1.0e-15, "{t0}");
    assert!((t1 - PI / 2.0).abs() < 1.0e-15, "{t1}");
    assert!((length.unwrap().0 - PI).abs() < 1.0e-12);
}

#[test]
fn a_closed_edge_on_a_curve_without_a_period_has_no_interval() {
    let mut builder = Builder::new();
    let a = builder.vertex([0.0, 0.0, 0.0]);
    let b = builder.vertex([1.0, 0.0, 0.0]);
    let line = builder.line(&a, &b);
    let mut ir = builder.finish(BodyKind::Wire);
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == line)
        .unwrap();
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(edge.carrier.curve().cloned());
    edge.ends.as_mut().unwrap().end = edge.ends.as_ref().unwrap().start.clone();
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    assert_eq!(
        interval.unwrap_err().reason,
        UnavailableReason::BoundaryEdgeRangeUnresolved
    );
    assert!(length.is_none());
}

fn without_vertices(mut ir: cadmpeg_ir::CadIr) -> cadmpeg_ir::CadIr {
    for edge in &mut ir.geometry.edges {
        edge.ends = None;
    }
    ir
}

#[test]
fn an_edge_with_no_vertex_on_a_clamped_closed_spline_admits_its_knot_domain() {
    let mut builder = Builder::new();
    let vertex = builder.vertex([0.0, 0.0, 0.0]);
    builder.closed_polyline(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        &vertex,
    );
    let ir = without_vertices(builder.finish(BodyKind::Wire));
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    assert_eq!(interval.unwrap(), [0.0, 4.0]);
    assert!((length.unwrap().0 - 4.0).abs() < 1.0e-12);
}

#[test]
fn an_edge_with_no_vertex_on_a_circle_admits_its_stated_range_only_where_it_closes() {
    for (range, closed) in [(None, true), (Some([0.0, PI]), false)] {
        let mut builder = Builder::new();
        let vertex = builder.vertex([3.0, 0.0, 0.0]);
        builder.circle(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            3.0,
            &vertex,
        );
        let mut ir = without_vertices(builder.finish(BodyKind::Wire));
        ir.geometry.curves[0].parameter_range =
            range.and_then(cadmpeg_ir::scalar::IncreasingParameterInterval::new);
        let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
        if closed {
            assert_eq!(interval.unwrap(), [0.0, 2.0 * PI]);
            assert!((length.unwrap().0 - 6.0 * PI).abs() < 1.0e-12);
        } else {
            assert_eq!(
                interval.unwrap_err().reason,
                UnavailableReason::BoundaryEdgeRangeUnresolved
            );
            assert!(length.is_none());
        }
    }
}

#[test]
fn a_vertex_near_a_knot_inverts_to_its_foot_point() {
    let mut builder = Builder::new();
    let start = builder.vertex([0.995, 0.0, 0.0]);
    let end = builder.vertex([2.0, 0.0, 0.0]);
    let polyline = builder.open_polyline(
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        &start,
        &end,
    );
    let mut ir = builder.finish(BodyKind::Wire);
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == polyline)
        .unwrap();
    edge.tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.01);
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    let [t0, t1] = interval.unwrap();
    assert!((t0 - 0.995).abs() < 1.0e-12, "{t0}");
    assert!((t1 - 2.0).abs() < 1.0e-12, "{t1}");
    assert!((length.unwrap().0 - 1.005).abs() < 1.0e-9);
}

#[test]
fn an_ellipse_quarter_integrates_to_its_series_length() {
    let mut builder = Builder::new();
    let start = builder.vertex([3.0, 0.0, 0.0]);
    let end = builder.vertex([0.0, 2.0, 0.0]);
    let arc = builder.circle(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
        &start,
    );
    let mut ir = builder.finish(BodyKind::Wire);
    let curve_id = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == arc)
        .and_then(|edge| edge.carrier.curve().cloned())
        .unwrap();
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap();
    curve.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            2.0,
        )
        .unwrap(),
    ));
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == arc)
        .unwrap();
    edge.ends.as_mut().unwrap().end = end;
    let [(interval, length)] = edges(&ir).try_into().ok().unwrap();
    let [t0, t1] = interval.unwrap();
    assert!((t1 - t0 - PI / 2.0).abs() < 1.0e-15);
    let m = 1.0 - 4.0 / 9.0;
    let mut term = 1.0_f64;
    let mut sum = 0.0_f64;
    for n in 0..200 {
        let n = f64::from(n);
        if n > 0.0 {
            term *= ((2.0 * n - 1.0) / (2.0 * n)).powi(2) * m;
        }
        sum += term / (1.0 - 2.0 * n);
    }
    let expected = 3.0 * PI / 2.0 * sum;
    let (value, method) = length.unwrap();
    assert_eq!(method, Method::BoundaryQuadrature);
    assert!(
        (value - expected).abs() < 1.0e-9 * expected,
        "{value} {expected}"
    );
}

fn cuboid_rows(
    placement: &super::Outcome<Placement>,
) -> Vec<(cadmpeg_ir::math::Point3, crate::report::EdgeMeasures)> {
    let ir = crate::test_support::builders::cuboid([0.0; 3], [2.0, 3.0, 4.0]);
    let ctx = service_context();
    let owners = Owners::new(&ir);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    ir.geometry
        .edges
        .iter()
        .map(|edge| {
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &index,
                work: &slice,
            };
            let geometry = measure_edge(&eval, &owners, edge, placement, Work::Row).unwrap();
            let stored = owners
                .vertex_position(edge.ends.as_ref().unwrap().start.as_str())
                .unwrap();
            (stored, geometry.row(&owners, None))
        })
        .collect()
}

#[test]
fn placed_endpoints_are_closed_form_and_name_the_body_transform() {
    let moved = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .unwrap();
    let placed = Placement::of(moved).unwrap();
    for (placement, offset, method, fields) in [
        (
            Ok(Placement::identity()),
            0.0,
            Method::Source,
            vec!["position"],
        ),
        (
            Ok(placed),
            5.0,
            Method::ClosedForm,
            vec!["position", "transform"],
        ),
    ] {
        for (stored, row) in cuboid_rows(&placement) {
            let start = row.start().measured().expect("a measured start");
            assert_eq!(start.method(), method);
            let point = start.value().value.get();
            assert_eq!(
                [point.x, point.y, point.z],
                [stored.x, stored.y, stored.z + offset]
            );
            let named: Vec<&str> = start
                .provenance()
                .iter()
                .map(crate::value::SourceField::field)
                .collect();
            assert_eq!(named, fields);
        }
    }
    let unresolved = super::Missing {
        reason: UnavailableReason::PlacementNonSimilarity,
        entity: Some("test:model:body#0000".to_owned()),
        message: "the body transform is not a similarity".to_owned(),
    };
    for (_, row) in cuboid_rows(&Err(unresolved)) {
        let start = row.start().unavailable().expect("an unavailable start");
        assert_eq!(start.reason(), UnavailableReason::PlacementNonSimilarity);
    }
}

/// A helix cache states no deviation; an exact construction needs none.
#[test]
fn an_edge_on_a_cache_of_unstated_deviation_is_named() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::ProceduralCurveId;

    for (exact, named) in [(true, false), (false, true)] {
        let mut builder = Builder::new();
        let start = builder.vertex([0.0, 0.0, 0.0]);
        let end = builder.vertex([1.0, 0.0, 0.0]);
        let line = builder.line(&start, &end);
        let mut ir = builder.finish(BodyKind::Wire);
        let edge = ir.geometry.edges.iter().find(|edge| edge.id == line);
        let curve_id = edge.and_then(|edge| edge.carrier.curve().cloned()).unwrap();
        let proc_id = ProceduralCurveId::mint("test:model:procedural_curve#p0").unwrap();
        let definition = if exact {
            ProceduralCurveDefinition::Exact { cache: None }
        } else {
            ProceduralCurveDefinition::Unknown {
                native_kind: None,
                record: None,
                cache: None,
            }
        };
        ir.geometry
            .procedural_curves
            .push(ProceduralCurve::new(proc_id.clone(), definition));
        let cache = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        let curve = ir.geometry.curves.iter_mut().find(|c| c.id == curve_id);
        curve.unwrap().geometry = CurveGeometry::Procedural {
            construction: proc_id,
            cache: Some(SolvedCurveGeometry::Nurbs(cache)),
        };
        let report = measure(&ir, &Selection::default());
        assert_eq!(
            report
                .caveats()
                .iter()
                .any(|caveat| caveat.code() == CaveatCode::CurveCacheDeviationUnstated),
            named,
            "exact {exact}: {:?}",
            report.caveats()
        );
    }
}

#[test]
fn curve_cache_fit_tolerance_admits_edge_range_inversion() {
    use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::ProceduralCurveId;

    let mut builder = Builder::new();
    let start = builder.vertex([0.0, 0.025, 0.0]);
    let end = builder.vertex([1.0, 0.025, 0.0]);
    let line = builder.line(&start, &end);
    let mut ir = builder.finish(BodyKind::Wire);
    let curve_id = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == line)
        .and_then(|edge| edge.carrier.curve().cloned())
        .unwrap();
    let proc_id = ProceduralCurveId::mint("test:model:procedural_curve#p0").unwrap();
    let cache = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proc_id.clone(),
        ProceduralCurveDefinition::Exact {
            cache: Some(LegacyCache::try_new(0.05).unwrap()),
        },
    ));
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap();
    curve.geometry = CurveGeometry::Procedural {
        construction: proc_id,
        cache: Some(SolvedCurveGeometry::Nurbs(cache)),
    };
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == line)
        .unwrap();
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id));
    let [(interval, _)] = edges(&ir).try_into().ok().unwrap();
    let [t0, t1] = interval.expect("cache_fit_tolerance 0.05 admits 0.025 offset");
    assert!(t0.abs() < 1.0e-9, "{t0}");
    assert!((t1 - 1.0).abs() < 1.0e-9, "{t1}");
}

/// Two coincident planes, and a parameterized tolerant intersection along +X
/// on them that stores `cache` as its solved curve.
fn charted_intersection_with_a_cache(
    cache: SolvedCurveGeometry,
) -> (cadmpeg_ir::CadIr, cadmpeg_ir::geometry::Curve) {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::intersection_curves::{
        TolerantIntersectionConstruction, TolerantIntersectionParameterization,
    };
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, Surface};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::Point2;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let supports = ["first", "second"].map(|name| {
        let id = SurfaceId::mint(format!("test:model:surface#{name}")).unwrap();
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        id
    });
    let curve = CurveId::mint("test:model:curve#charted").unwrap();
    ir.geometry
        .curves
        .push(Curve::new(curve.clone(), CurveGeometry::Solved(cache)));
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    let along = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    let definition = ProceduralCurveDefinition::TolerantIntersection {
        construction: TolerantIntersectionConstruction::try_new(supports, ends, 1.0e-6).unwrap(),
        parameterization: Some(
            TolerantIntersectionParameterization::try_new([along.clone(), along], [0.0, 1.0])
                .unwrap(),
        ),
        cache: None,
    };
    let id = ProceduralCurveId::mint("test:model:procedural#charted").unwrap();
    ir.geometry
        .add_procedural_curve(&curve, ProceduralCurve::new(id, definition))
        .unwrap();
    let record = ir.geometry.curves[0].clone();
    assert!(record.geometry.solved_cache().is_some());
    (ir, record)
}

#[test]
fn a_parameterized_tolerant_intersection_is_read_on_its_supports_before_its_cache() {
    let above = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let (ir, curve) = charted_intersection_with_a_cache(SolvedCurveGeometry::Line(above.unwrap()));
    let ctx = service_context();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
    let slice = pass.edge_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &slice,
    };
    let chart = CurveChart::new(&index, &curve, Placement::identity()).unwrap();
    assert_eq!(chart.point(&eval, 0.5).unwrap(), Point3::new(0.5, 0.0, 0.0));
}

#[test]
fn a_cache_that_is_not_read_states_no_domain_breaks_or_period() {
    let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![2.0, 2.0, 3.0, 3.0],
        vec![Point3::new(0.0, 0.0, 1.0), Point3::new(1.0, 0.0, 1.0)],
        None,
        false,
    )
    .unwrap();
    let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    for cache in [
        SolvedCurveGeometry::Nurbs(nurbs),
        SolvedCurveGeometry::Circle(circle),
    ] {
        let (ir, curve) = charted_intersection_with_a_cache(cache);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let chart = CurveChart::new(&index, &curve, Placement::identity()).unwrap();
        assert_eq!(chart.domain(), None);
        assert_eq!(chart.breaks(), Vec::<f64>::new());
        assert_eq!(chart.period(), None);
        assert_eq!(chart.cubic_box_magnitude(), None);
    }
}
