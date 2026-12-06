// SPDX-License-Identifier: Apache-2.0
//! Bounded-curve wrappers.

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_parasolid::records::node_type::TRIMMED_CURVE;
use cadmpeg_parasolid::records::{NodeFields, PrimaryRecords};

use super::index::CarrierIndex;
use super::sp_curve::SurfaceCurveCarrier;
use super::{CurveCarrier, LEN_TO_MM};

const TAG: u8 = 0x85;
const PAYLOAD_LEN: usize = 8 * 8;
const POINT_TOLERANCE_MM: f64 = 1.0e-8 * LEN_TO_MM;
/// The departure admitted between a bounded `SP_CURVE`'s stored end points
/// and the support evaluated through its pcurve (spec §7.6).
pub(super) const SURFACE_POINT_TOLERANCE_MM: f64 = 1.0e-5;

pub(super) fn point_at(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    Ok(match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            Some(Point3::new(
                origin.x + parameter * direction.x * LEN_TO_MM,
                origin.y + parameter * direction.y * LEN_TO_MM,
                origin.z + parameter * direction.z * LEN_TO_MM,
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let tangent = axis.cross(*ref_direction);
            Some(Point3::new(
                center.x
                    + radius * (parameter.cos() * ref_direction.x + parameter.sin() * tangent.x),
                center.y
                    + radius * (parameter.cos() * ref_direction.y + parameter.sin() * tangent.y),
                center.z
                    + radius * (parameter.cos() * ref_direction.z + parameter.sin() * tangent.z),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            let minor_direction = axis.cross(*major_direction);
            Some(Point3::new(
                center.x
                    + major_radius * parameter.cos() * major_direction.x
                    + minor_radius * parameter.sin() * minor_direction.x,
                center.y
                    + major_radius * parameter.cos() * major_direction.y
                    + minor_radius * parameter.sin() * minor_direction.y,
                center.z
                    + major_radius * parameter.cos() * major_direction.z
                    + minor_radius * parameter.sin() * minor_direction.z,
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => {
            let Ok(degree) = usize::try_from(curve.degree()) else {
                return Ok(None);
            };
            let domain = [curve.knots()[degree], curve.knots()[curve.pole_count()]];
            if !(domain[0]..=domain[1]).contains(&parameter) {
                return Ok(None);
            }
            super::evaluation::nurbs_curve_point(ctx, curve, parameter)?
                .map(cadmpeg_ir::units::FinitePoint3::get)
        }
        _ => None,
    })
}

fn close(left: Point3, right: Point3) -> bool {
    (left.x - right.x).abs() <= POINT_TOLERANCE_MM
        && (left.y - right.y).abs() <= POINT_TOLERANCE_MM
        && (left.z - right.z).abs() <= POINT_TOLERANCE_MM
}

/// One decoded `00 85` wrapper.
pub(super) enum Wrapper {
    /// A wrapper of an exact curve whose stored bounds agree with it.
    Curve(CurveCarrier),
    /// A wrapper of a surface-intersection chart: the chart between its
    /// stored parameters, on the chart's supports (spec §7.3).
    Intersection(super::intersection::IntersectionCarrier),
    /// A wrapper of an intersection whose chart is absent: the curve is the
    /// intersection of `supports` from `start` to `finish`.
    Traced {
        attr: u32,
        offset: usize,
        end: usize,
        supports: [u32; 2],
        start: Point3,
        finish: Point3,
    },
    /// A wrapper of an `SP_CURVE` whose stored ends are its support through
    /// its pcurve at the stored parameters (spec §7.6).
    SurfaceCurve(Box<SurfaceCurveCarrier>),
}

/// Which wrappers a scan decodes: those of exact curves, those of
/// intersection curves, which are indexed after the exact carriers, or those
/// of `SP_CURVE`s, which are indexed after the supports they are read on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    Exact,
    Intersections,
    SurfaceCurves,
}

fn header(bytes: &[u8], start: usize) -> Option<(u32, u32, usize)> {
    let mut at = start;
    let attr = cadmpeg_parasolid::pointer::read_at(bytes, &mut at)?;
    (attr > 1).then_some(())?;
    View::u32_be_at(bytes, at)?;
    at += 4;
    super::native_refs::<5>(bytes, &mut at)?;
    matches!(bytes.get(at), Some(b'+' | b'-')).then_some(())?;
    at += 1;
    let source = cadmpeg_parasolid::pointer::read_at(bytes, &mut at)?;
    (source > 1).then_some((attr, source, at))
}

pub(super) fn record_end(bytes: &[u8], off: usize) -> Option<usize> {
    super::record_starts(bytes, off, TAG)
        .filter_map(|start| header(bytes, start))
        .filter_map(|(_, _, data)| {
            let end = data.checked_add(PAYLOAD_LEN)?;
            (0..8)
                .all(|index| View::f64_be_at(bytes, data + index * 8).is_some_and(f64::is_finite))
                .then_some(end)
        })
        .min()
}

/// One `00 85` record: a bounded use of the `source` curve with its stored
/// start and end points and parameters.
#[derive(Debug, Clone)]
pub(super) struct Bounded {
    attr: u32,
    /// Tag-byte offset in the stream.
    offset: usize,
    end: usize,
    source: u32,
    values: [FiniteReal; 8],
}

impl Bounded {
    pub(super) fn attr(&self) -> u32 {
        self.attr
    }
}

/// Scan a stream for `00 85` records whose eight values are finite.
pub(super) fn records(bytes: &[u8]) -> Vec<Bounded> {
    let mut out = Vec::new();
    // A buffer shorter than the two-byte tag holds no wrapper.
    let Some(scan_end) = bytes.len().checked_sub(2) else {
        return out;
    };
    for off in 0..scan_end {
        if bytes.get(off..off + 2) != Some(&[0x00, TAG]) {
            continue;
        }
        for (attr, source, values_at) in
            super::record_starts(bytes, off, TAG).filter_map(|start| header(bytes, start))
        {
            let mut values = [FiniteReal::ZERO; 8];
            let read = values.iter_mut().enumerate().all(|(index, value)| {
                View::f64_be_at(bytes, values_at + index * 8)
                    .and_then(FiniteReal::new)
                    .map(|parsed| *value = parsed)
                    .is_some()
            });
            if read {
                out.push(Bounded {
                    attr,
                    offset: off,
                    end: values_at + PAYLOAD_LEN,
                    source,
                    values,
                });
            }
        }
    }
    out
}

/// The `TRIMMED_CURVE` records of a node sequence whose body starts at
/// `body_offset`, in stream order; `None` when a base field of a node does
/// not read or two nodes share an index. Offsets are body-relative.
pub(super) fn from_nodes(records: &PrimaryRecords<'_>, body_offset: usize) -> Option<Vec<Bounded>> {
    from_nodes_of(&records.nodes().collect::<Vec<_>>(), body_offset)
}

/// [`from_nodes`] over any node instances, in stream order.
pub(super) fn from_nodes_of<N: NodeFields>(
    nodes: &[N],
    body_offset: usize,
) -> Option<Vec<Bounded>> {
    let mut out = Vec::new();
    let mut indices = HashSet::new();
    for node in nodes.iter().filter(|node| node.kind() == TRIMMED_CURVE) {
        indices.insert(node.index()).then_some(())?;
        let sensed = matches!(node.char("sense")?, b'+' | b'-');
        let source = node.pointer("basis_curve")?;
        let [start, end] = [node.vector("point_1")?, node.vector("point_2")?];
        let parameters = [node.real("parm_1")?, node.real("parm_2")?];
        let offset = node.range().start.checked_sub(body_offset)?;
        let record_end = node.range().end.checked_sub(body_offset)?;
        let mut values = [FiniteReal::ZERO; 8];
        let finite = start
            .into_iter()
            .chain(end)
            .chain(parameters)
            .zip(&mut values)
            .all(|(raw, value)| FiniteReal::new(raw).map(|parsed| *value = parsed).is_some());
        if sensed && finite && node.index() > 1 && source > 1 {
            out.push(Bounded {
                attr: node.index(),
                offset,
                end: record_end,
                source,
                values,
            });
        }
    }
    Some(out)
}

/// Decode the `00 85` `records` whose stored bounds agree with their source
/// curve.
pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    records: &[Bounded],
    carriers: &CarrierIndex,
    pass: Pass,
) -> Result<Vec<Wrapper>, CodecError> {
    let mut out = Vec::new();
    if pass == Pass::SurfaceCurves && !carriers.has_sp_curves() {
        return Ok(out);
    }
    for record in records {
        let Bounded {
            attr,
            offset: off,
            end: record_end,
            source: source_attr,
            ref values,
        } = *record;
        let start = Point3::new(
            values[0].get() * LEN_TO_MM,
            values[1].get() * LEN_TO_MM,
            values[2].get() * LEN_TO_MM,
        );
        let end = Point3::new(
            values[3].get() * LEN_TO_MM,
            values[4].get() * LEN_TO_MM,
            values[5].get() * LEN_TO_MM,
        );
        if pass == Pass::SurfaceCurves {
            if let Some(carrier) = surface_curve_at(ctx, carriers, off, attr, source_attr, values)?
            {
                out.push(Wrapper::SurfaceCurve(Box::new(carrier)));
            }
            continue;
        }
        let source = match (pass, carriers.curve(source_attr)) {
            (Pass::Exact, Some(super::index::IndexedCurve::Exact(source))) => source,
            (Pass::Intersections, Some(super::index::IndexedCurve::Derived(chart))) => {
                if let Some(bounded) = chart.bounded(
                    attr,
                    off..record_end,
                    [start, end],
                    [values[6].get(), values[7].get()],
                ) {
                    out.push(Wrapper::Intersection(bounded));
                }
                continue;
            }
            (Pass::Intersections, None) => {
                if let Some(supports) = carriers.chartless_intersection(source_attr) {
                    out.push(Wrapper::Traced {
                        attr,
                        offset: off,
                        end: record_end,
                        supports,
                        start,
                        finish: end,
                    });
                }
                continue;
            }
            _ => continue,
        };
        let geometry = &source.geometry;
        let Some(evaluated_start) = point_at(ctx, geometry, values[6].get())? else {
            continue;
        };
        let Some(evaluated_end) = point_at(ctx, geometry, values[7].get())? else {
            continue;
        };
        if !close(start, evaluated_start) || !close(end, evaluated_end) {
            continue;
        }
        out.push(Wrapper::Curve(CurveCarrier {
            marker_reversed: None,
            attr,
            offset: off,
            end: record_end,
            geometry: geometry.clone(),
            parameter_range: Some(cadmpeg_ir::units::FiniteVector::from([
                values[6], values[7],
            ])),
        }));
    }
    Ok(out)
}

/// The `SP_CURVE` wrapper at `off` when its stored ends are on the support
/// within [`SURFACE_POINT_TOLERANCE_MM`].
fn surface_curve_at(
    ctx: &DecodeContext<'_>,
    carriers: &CarrierIndex,
    off: usize,
    attr: u32,
    source_attr: u32,
    values: &[FiniteReal; 8],
) -> Result<Option<SurfaceCurveCarrier>, CodecError> {
    let Some(source) = carriers.sp_curve(source_attr) else {
        return Ok(None);
    };
    let Some(resolved) = carriers.sp_curve_support(source.surface) else {
        return Ok(None);
    };
    let support = resolved.support();
    let Some(pcurve) = support.pcurve(&source.pcurve) else {
        return Ok(None);
    };
    let point = |first: usize| {
        Point3::new(
            values[first].get() * LEN_TO_MM,
            values[first + 1].get() * LEN_TO_MM,
            values[first + 2].get() * LEN_TO_MM,
        )
    };
    let points = [point(0), point(3)];
    let parameter_range = [values[6].get(), values[7].get()];
    for (t, stored) in parameter_range.iter().zip(points) {
        let Some(on_support) = support.point(ctx, &pcurve, *t)? else {
            return Ok(None);
        };
        let departure = on_support.distance(stored);
        if departure.is_nan() || departure > SURFACE_POINT_TOLERANCE_MM {
            return Ok(None);
        }
    }
    Ok(Some(SurfaceCurveCarrier {
        attr,
        offset: off,
        surface: source.surface,
        pcurve,
        parameter_range,
        points,
        sweep: support.sweep().cloned(),
        offset_support: support.offset().cloned(),
    }))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Vector3;

    use super::super::index::CarrierIndex;
    use super::super::CurveCarrier;
    use super::{point_at, TAG};

    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::math::Point3;

    const EPS_COORD: f64 = 1.0e-12;

    fn scan(
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        carriers: &CarrierIndex,
        pass: super::Pass,
    ) -> Result<Vec<super::Wrapper>, cadmpeg_core::CodecError> {
        super::resolve(ctx, &super::records(bytes), carriers, pass)
    }

    fn wrapper(end_y: f64, has_ff: bool) -> Vec<u8> {
        let mut bytes = vec![0x00, TAG];
        if has_ff {
            bytes.push(0xff);
        }
        bytes.extend_from_slice(&20u16.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());
        for reference in [1u16, 2, 3, 4, 1] {
            bytes.extend_from_slice(&reference.to_be_bytes());
        }
        bytes.push(0x2b);
        bytes.extend_from_slice(&10u16.to_be_bytes());
        for value in [0.0, 0.0, 0.0, 0.0, end_y, 0.0, 0.0, end_y] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes
    }

    fn carriers() -> CarrierIndex {
        let mut carriers = CarrierIndex::default();
        carriers.insert(super::super::Carrier::Curve(CurveCarrier {
            marker_reversed: None,
            attr: 10,
            offset: 100,
            end: 120,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .expect("valid line fixture"),
            )),
            parameter_range: None,
        }));
        carriers
    }

    fn nurbs_carriers() -> CarrierIndex {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 0.005, 0.005],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 5.0, 0.0)],
            None,
            false,
        )
        .expect("valid NURBS fixture");
        let mut carriers = CarrierIndex::default();
        carriers.insert(super::super::Carrier::Curve(CurveCarrier {
            marker_reversed: None,
            attr: 10,
            offset: 100,
            end: 120,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            parameter_range: None,
        }));
        carriers
    }

    #[test]
    fn parasolid_subset_decodes_low_and_high_degree_nurbs_sources() {
        let bytes = wrapper(0.005, false);
        let carriers = nurbs_carriers();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        assert_eq!(
            scan(&ctx, &bytes, &carriers, super::Pass::Exact)
                .unwrap()
                .len(),
            1
        );

        // Degree 16 needs a heap basis of 17 `f64` slots; lower degrees
        // evaluate in inline storage.
        let degree = 16_u32;
        let slots = 17_usize;
        let mut knots = vec![0.0; slots];
        knots.extend(vec![0.005; slots]);
        let spline = NurbsCurve::from_lanes(
            degree,
            knots,
            (0..slots)
                .map(|pole| {
                    Point3::new(
                        0.0,
                        5.0 * f64::from(u32::try_from(pole).expect("pole")) / 16.0,
                        0.0,
                    )
                })
                .collect(),
            None,
            false,
        )
        .expect("degree-16 version of the same line");
        let mut spline_carriers = CarrierIndex::default();
        spline_carriers.insert(super::super::Carrier::Curve(CurveCarrier {
            marker_reversed: None,
            attr: 10,
            offset: 100,
            end: 120,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)),
            parameter_range: None,
        }));
        assert_eq!(
            scan(&ctx, &bytes, &spline_carriers, super::Pass::Exact)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn decodes_bounds_that_evaluate_on_the_source_curve() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let decoded = scan(
            &ctx,
            &wrapper(0.005, false),
            &carriers(),
            super::Pass::Exact,
        )
        .expect("subset scan");
        assert_eq!(decoded.len(), 1);
        let super::Wrapper::Curve(carrier) = &decoded[0] else {
            panic!("an exact curve wrapper");
        };
        assert_eq!(carrier.attr, 20);
        assert!(matches!(
            carrier.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ));
        assert_eq!(
            carrier
                .parameter_range
                .map(cadmpeg_ir::units::FiniteVector::get),
            Some([0.0, 0.005])
        );
    }

    #[test]
    fn wide_wrapper_pointers_preserve_the_source_and_parameter_interval() {
        for key in [0x7fff, 0x8000, 0xffff, 0x1_0000] {
            let source = key + 1;
            let bytes = crate::test_support::parasolid::wide::bounded_curve(
                key,
                source,
                &[0.0, 0.0, 0.0, 0.0, 0.005, 0.0, 0.0, 0.005],
            );
            let mut carriers = carriers();
            let mut line = carriers.curve(10).unwrap().carrier().clone();
            line.attr = source;
            carriers.insert(super::super::Carrier::Curve(line));
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
            let decoded = scan(&ctx, &bytes, &carriers, super::Pass::Exact).unwrap();
            assert_eq!(decoded.len(), 1);
            let super::Wrapper::Curve(carrier) = &decoded[0] else {
                panic!("bounded LINE");
            };
            assert_eq!(carrier.attr, key);
            assert_eq!(carrier.end, bytes.len());
            assert_eq!(
                carrier
                    .parameter_range
                    .map(cadmpeg_ir::units::FiniteVector::get),
                Some([0.0, 0.005])
            );
        }
    }

    #[test]
    fn bounded_endpoints_use_the_native_linear_resolution_in_millimetres() {
        for (departure_m, expected) in [(0.5e-8, 1), (1.0e-8, 1), (2.0e-8, 0)] {
            let bytes = crate::test_support::parasolid::wide::bounded_curve(
                20,
                10,
                &[departure_m, 0.0, 0.0, departure_m, 0.005, 0.0, 0.0, 0.005],
            );
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
            assert_eq!(
                scan(&ctx, &bytes, &carriers(), super::Pass::Exact)
                    .unwrap()
                    .len(),
                expected
            );
        }
    }

    #[test]
    fn decodes_optional_ff_header() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        assert_eq!(
            scan(&ctx, &wrapper(0.005, true), &carriers(), super::Pass::Exact)
                .expect("subset scan")
                .len(),
            1
        );
    }

    #[test]
    fn rejects_bounds_that_do_not_evaluate_on_the_source_curve() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let mut bytes = wrapper(0.005, false);
        bytes[21 + 3 * 8..21 + 4 * 8].copy_from_slice(&0.001f64.to_be_bytes());
        assert!(scan(&ctx, &bytes, &carriers(), super::Pass::Exact)
            .expect("subset scan")
            .is_empty());
    }

    #[test]
    fn evaluates_rational_nurbs_in_homogeneous_coordinates() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
            Some(vec![1.0, 2.0]),
            false,
        )
        .expect("valid rational test NURBS");
        let point = point_at(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            0.5,
        )
        .expect("evaluate the point")
        .expect("valid NURBS parameter");
        assert!((point.x - 20.0 / 3.0).abs() < EPS_COORD);
    }

    #[test]
    fn numerical_audit_subset_uses_shared_nurbs_evaluation() {
        for (d, w) in [(1., 1.), (1e-16, 1.), (1., 1e-20)] {
            let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0., 0., d, d],
                    vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
                    Some(vec![w, w]),
                    false,
                )
                .unwrap(),
            ));
            assert_eq!(
                point_at(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &curve,
                    0.75 * d
                )
                .expect("evaluate the point"),
                Some(Point3::new(0.75, 0., 0.))
            );
            assert!(point_at(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &curve,
                2. * d
            )
            .expect("evaluate the point")
            .is_none());
        }
    }

    /// A wrapper 20 of source 10 from `start` to `end` in metres over the
    /// source parameters `parameters`.
    fn wrapper_of(start: [f64; 3], end: [f64; 3], parameters: [f64; 2]) -> Vec<u8> {
        let mut bytes = vec![0x00, TAG];
        bytes.extend_from_slice(&20u16.to_be_bytes());
        bytes.extend_from_slice(&[0; 14]);
        bytes.push(0x2b);
        bytes.extend_from_slice(&10u16.to_be_bytes());
        for value in start.into_iter().chain(end).chain(parameters) {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn a_wrapper_of_an_intersection_is_read_in_the_intersection_pass() {
        // Chart 10 runs from (0, 0, 0) to (10, 0, 0) to (10, 10, 0) mm.
        let chart = super::super::intersection::IntersectionCarrier {
            carrier: CurveCarrier {
                marker_reversed: None,
                attr: 10,
                offset: 100,
                end: 120,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 10.0, 20.0, 20.0],
                        vec![
                            Point3::new(0.0, 0.0, 0.0),
                            Point3::new(10.0, 0.0, 0.0),
                            Point3::new(10.0, 10.0, 0.0),
                        ],
                        None,
                        false,
                    )
                    .unwrap(),
                )),
                parameter_range: None,
            },
            support_data: super::super::intersection::IntersectionSupportData {
                supports: [2, 3],
                fit_tolerance_mm: Some(0.01),
                support_uv: None,
            },
        };
        let bytes = wrapper_of([0.005, 0.0, 0.0], [0.01, 0.005, 0.0], [5.0, 15.0]);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let mut charted = CarrierIndex::default();
        charted.insert_intersection(chart);
        assert!(scan(&ctx, &bytes, &charted, super::Pass::Exact)
            .unwrap()
            .is_empty());
        let decoded = scan(&ctx, &bytes, &charted, super::Pass::Intersections).unwrap();
        let [super::Wrapper::Intersection(bounded)] = decoded.as_slice() else {
            panic!("expected one bounded chart");
        };
        assert_eq!(
            (bounded.carrier.attr, bounded.carrier.end),
            (20, bytes.len())
        );
        assert_eq!(bounded.support_data.supports, [2, 3]);

        let mut chartless = CarrierIndex::default();
        chartless.insert_chartless(10, [2, 3]);
        let decoded = scan(&ctx, &bytes, &chartless, super::Pass::Intersections).unwrap();
        let [super::Wrapper::Traced {
            attr,
            end,
            supports,
            start,
            finish,
            ..
        }] = decoded.as_slice()
        else {
            panic!("expected one traced wrapper");
        };
        assert_eq!((*attr, *end, *supports), (20, bytes.len(), [2, 3]));
        assert_eq!(*start, Point3::new(5.0, 0.0, 0.0));
        assert_eq!(*finish, Point3::new(10.0, 5.0, 0.0));
    }

    #[test]
    fn trimmed_curve_nodes_give_bounded_records() {
        use crate::brep::topology::nodes::sequence;
        use crate::test_support::parasolid::sequence::{
            sequence_of,
            F::{C, I, P, R, V},
        };
        let trimmed = |sense, source, end_x| {
            vec![
                I(1),
                P(1),
                P(1),
                P(1),
                P(1),
                P(1),
                C(sense),
                P(source),
                V([0.0, 0.0, 0.0]),
                V([end_x, 0.0, 0.0]),
                R(0.0),
                R(0.5),
            ]
        };
        let (payload, body_offset) = sequence_of(&[
            (133, 3, trimmed(b'+', 7, 0.001)),
            (133, 4, trimmed(b'?', 7, 0.001)),
            (133, 5, trimmed(b'-', 1, 0.001)),
            (133, 6, trimmed(b'+', 7, f64::NAN)),
        ]);
        let records = sequence(&payload).unwrap();
        let bounded = super::from_nodes(&records, body_offset).unwrap();
        assert_eq!(bounded.len(), 1);
        let record = &bounded[0];
        assert_eq!((record.attr, record.source), (3, 7));
        let first = records.nodes().next().unwrap();
        assert_eq!(record.offset, first.range().start - body_offset);
        assert_eq!(record.end, first.range().end - body_offset);
        assert_eq!(record.values[3].get(), 0.001);
        assert_eq!(record.values[7].get(), 0.5);
        let (payload, body_offset) = sequence_of(&[
            (133, 3, trimmed(b'+', 7, 0.001)),
            (133, 3, trimmed(b'+', 7, 0.001)),
        ]);
        let records = sequence(&payload).unwrap();
        assert!(super::from_nodes(&records, body_offset).is_none());
    }
}
