// SPDX-License-Identifier: Apache-2.0

use super::add_polygon_hole;
use super::adjacent_quad_sheet;
use super::make_planar_nurbs_trimmed_face;
use super::mixed_plane_nurbs_sheet;
use super::polygon_sheet;
use super::rectangular_nurbs_patch;
use super::write_and_decode;
use crate::RhinoArchiveVersion;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::CadIr;

#[test]
fn shared_rational_nurbs_edge_round_trips_c3_and_reversed_c2() {
    let mut ir = adjacent_quad_sheet();
    let edge = &mut ir.geometry.edges[1];
    edge.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some([2.0, 5.0])).unwrap();
    ir.geometry.curves[1].geometry =
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                2,
                vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.25, 0.5, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                ],
                Some(vec![1.0, 0.75, 1.0]),
                false,
            )
            .expect("valid shared edge"),
        ));
    let expected = ir.geometry.curves[1].geometry.clone();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        let shared = decoded
            .ir()
            .geometry
            .edges
            .iter()
            .find(|edge| {
                edge.param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
                    == Some([2.0, 5.0])
            })
            .expect("NURBS edge domain");
        let curve = decoded
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| shared.curve() == Some(&curve.id))
            .expect("NURBS C3");
        assert_eq!(curve.geometry, expected, "{version:?}");
        let uses = decoded
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == shared.id)
            .collect::<Vec<_>>();
        assert_eq!(uses.len(), 2, "{version:?}");
        assert_ne!(uses[0].sense, uses[1].sense, "{version:?}");
        for use_ in uses {
            let pcurve = decoded
                .ir()
                .geometry
                .pcurves
                .iter()
                .find(|pcurve| use_.pcurves.first().map(|use_| &use_.pcurve) == Some(&pcurve.id))
                .expect("projected NURBS C2");
            assert!(matches!(
                pcurve.geometry,
                cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. }
            ));
        }
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn explicit_nurbs_pcurves_round_trip_owned_geometry_and_tolerance() {
    assert_explicit_nurbs_pcurves_round_trip(&explicit_nurbs_pcurve_sheet(false));
}

#[test]
fn a_pcurve_with_a_reversed_wrapper_is_written_along_its_use() {
    assert_explicit_nurbs_pcurves_round_trip(&explicit_nurbs_pcurve_sheet(true));
}

fn explicit_nurbs_pcurve_sheet(wrapped: bool) -> CadIr {
    let mut ir = adjacent_quad_sheet();
    ir.geometry.edges[1].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[1].curve().cloned(),
        Some([2.0, 5.0]),
    )
    .unwrap();
    ir.geometry.curves[1].geometry =
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                2,
                vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.25, 0.5, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                ],
                Some(vec![1.0, 0.75, 1.0]),
                false,
            )
            .expect("valid explicit edge"),
        ));
    for (coedge, reversed) in [(1_usize, false), (7, true)] {
        let id: cadmpeg_ir::ids::PcurveId = format!("cadir:model:pcurve#explicit.{coedge}")
            .try_into()
            .expect("valid identity");
        let mut control_points = vec![
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.25, 0.5),
            cadmpeg_ir::math::Point2::new(1.0, 1.0),
        ];
        let wrapper_reversed = wrapped && reversed;
        if reversed && !wrapped {
            control_points.reverse();
        }
        ir.geometry
            .pcurves
            .push(cadmpeg_ir::geometry::pcurve::Pcurve {
                id: id.clone(),
                geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                    nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                        2,
                        vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
                        control_points,
                        Some(vec![1.0, 0.75, 1.0]),
                        false,
                    )
                    .expect("valid explicit pcurve"),
                },
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    Some(wrapper_reversed),
                    Some(
                        cadmpeg_ir::scalar::FiniteVector::new([2.0, 5.0])
                            .expect("finite fixture range"),
                    ),
                    Some(
                        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.001)
                            .expect("finite non-negative fixture tolerance"),
                    ),
                ),
            });
        ir.geometry.coedges[coedge].pcurves = vec![cadmpeg_ir::topology::PcurveUse {
            parameter_range: wrapper_reversed.then(|| {
                cadmpeg_ir::scalar::DirectedParameterRange::new([5.0, 2.0])
                    .expect("finite fixture range")
            }),
            ..cadmpeg_ir::topology::PcurveUse::new(id)
        }];
    }
    ir
}

fn assert_explicit_nurbs_pcurves_round_trip(ir: &CadIr) {
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(ir, version);
        let explicit = decoded
            .ir()
            .geometry
            .pcurves
            .iter()
            .filter(|pcurve| {
                pcurve
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
                    == Some(0.001)
            })
            .collect::<Vec<_>>();
        assert_eq!(explicit.len(), 2, "{version:?}");
        assert!(explicit.iter().all(|pcurve| {
            pcurve.wrapper_reversed() == Some(false)
                && pcurve
                    .parameter_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
                    == Some([2.0, 5.0])
                && matches!(
                    pcurve.geometry,
                    cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. }
                )
        }));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

/// Two faces whose stated pcurves are those of their shared edge, or differ
/// from them in the last digits.
fn sheet_with_stated_pcurves(last_digits: f64) -> CadIr {
    let mut ir = explicit_nurbs_pcurve_sheet(false);
    let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) =
        &mut ir.geometry.curves[1].geometry
    else {
        panic!("a NURBS edge curve");
    };
    curve
        .try_map_control_points(|index, point| {
            let mut point = point.get();
            if index == 1 {
                point.x += last_digits;
            }
            cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure("a finite pole".into())
            })
        })
        .expect("the moved pole");
    ir
}

fn invalid_records(ir: &CadIr) -> usize {
    let (decoded, losses) = super::written(ir);
    assert_eq!(decoded.geometry.faces.len(), 2, "{losses:?}");
    losses
        .iter()
        .filter(|loss| loss.starts_with("export/record.invalid: pcurve"))
        .count()
}

#[test]
fn a_planar_pcurve_ends_within_the_tolerance_of_its_vertex() {
    for last_digits in [0.0, 1.0e-12] {
        for (tolerance, misses) in [(Some(0.01), 0), (None, 2)] {
            let mut ir = sheet_with_stated_pcurves(last_digits);
            let ends = ir.geometry.edges[1].ends.clone().expect("a bounded edge");
            for vertex in &mut ir.geometry.vertices {
                if vertex.id != ends.start && vertex.id != ends.end {
                    continue;
                }
                vertex.tolerance = tolerance.and_then(cadmpeg_ir::scalar::PositiveLength::new);
                let point = ir
                    .geometry
                    .points
                    .iter_mut()
                    .find(|point| point.id == vertex.point)
                    .expect("the point of the vertex");
                let at = point.position().get();
                let beside = Point3::new(at.x + 0.005, at.y, at.z);
                point.set_position(
                    cadmpeg_ir::scalar::FinitePoint3::new(beside).expect("a finite point"),
                );
            }
            assert_eq!(
                invalid_records(&ir),
                misses,
                "last digits {last_digits}, vertex tolerance {tolerance:?}"
            );
        }
    }
}

/// The second of two pcurves of one edge use leaves the edge by less than the
/// fit tolerance that it alone states.
#[test]
fn joined_pcurves_keep_the_largest_fit_tolerance() {
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 4.0, 0.0),
        Point3::new(0.0, 4.0, 0.0),
    ]);
    make_planar_nurbs_trimmed_face(&mut ir);
    let mut part = |key: &str, knots: Vec<f64>, poles: Vec<[f64; 2]>, fit: Option<f64>| {
        let id: cadmpeg_ir::ids::PcurveId = format!("cadir:model:pcurve#part.{key}")
            .try_into()
            .expect("valid identity");
        let poles = poles
            .into_iter()
            .map(cadmpeg_ir::math::Point2::from)
            .collect();
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(1, knots, poles, None, false)
                    .expect("a valid pcurve"),
            },
            metadata: PcurveMetadata::general(
                None,
                None,
                fit.map(|fit| FitTolerance::try_new(fit).expect("a fit tolerance")),
            ),
        });
        cadmpeg_ir::topology::PcurveUse::new(id)
    };
    let uses = vec![
        part(
            "first",
            vec![0.0, 0.0, 2.0, 2.0],
            vec![[0.0, 0.0], [2.0, 0.0]],
            None,
        ),
        part(
            "second",
            vec![2.0, 2.0, 3.0, 4.0, 4.0],
            vec![[2.0, 0.0], [3.0, 0.005], [4.0, 0.0]],
            Some(0.01),
        ),
    ];
    let replaced = std::mem::replace(&mut ir.geometry.coedges[0].pcurves, uses);
    ir.geometry
        .pcurves
        .retain(|pcurve| replaced.iter().all(|use_| use_.pcurve != pcurve.id));
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.starts_with("export/record.invalid")),
        "{losses:?}"
    );
}

#[test]
fn inconsistent_explicit_pcurve_is_written_and_named_invalid() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    let id: cadmpeg_ir::ids::PcurveId = "cadir:model:pcurve#mismatch"
        .try_into()
        .expect("valid identity");
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: id.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 1.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                ir.geometry.edges[0].param_range(),
                None,
            ),
        });
    ir.geometry.coedges[0].pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(id)];
    let (report, decoded) = super::write_and_decode(&ir, crate::RhinoArchiveVersion::V8);
    let losses = report
        .losses
        .iter()
        .map(|loss| format!("{}: {}", loss.code, loss.message))
        .collect::<Vec<_>>();
    assert!(
        decoded.ir().geometry.bodies.is_empty(),
        "inconsistent Brep must not commit as a body"
    );
    assert!(!decoded.ir().geometry.curves.is_empty());
    assert!(!decoded.ir().geometry.surfaces.is_empty());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::TopologyBrepFallback.kind()),
        "{:?}",
        decoded.report().losses
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("export/record.invalid")
                && loss.contains("misses edge curve")),
        "{losses:?}"
    );
}

#[test]
fn a_pcurve_use_on_another_surface_is_left_out_of_the_face() {
    let mut ir = rectangular_nurbs_patch();
    let other: cadmpeg_ir::ids::PcurveId = "cadir:model:pcurve#other-face"
        .try_into()
        .expect("valid identity");
    let mut metadata = cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
        None,
        Some(cadmpeg_ir::scalar::FiniteVector::new([20.0, 23.0]).expect("finite fixture range")),
        None,
    );
    if let cadmpeg_ir::geometry::pcurve::PcurveMetadata::General { form } = &mut metadata {
        form.support_surface = Some(
            "cadir:model:surface#elsewhere"
                .try_into()
                .expect("valid identity"),
        );
    }
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: other.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata,
        });
    ir.geometry.coedges[0]
        .pcurves
        .push(cadmpeg_ir::topology::PcurveUse::new(other));

    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert_eq!(decoded.geometry.pcurves.len(), 4, "{losses:?}");
    cadmpeg_measure::test_support::round_trip::measures_agree(
        "NURBS patch",
        &rectangular_nurbs_patch(),
        &decoded,
    )
    .expect("the round trip keeps its measured geometry");
    assert!(
        !losses.iter().any(|loss| loss.starts_with(
            &crate::loss::RhinoLossCode::WriterRecordOmitted
                .kind()
                .to_string()
        ) && !loss.contains("cadir:model:pcurve#other-face")),
        "{losses:?}"
    );
}

#[test]
fn explicit_line_pcurve_round_trips_as_native_c2() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    let id: cadmpeg_ir::ids::PcurveId = "cadir:model:pcurve#line"
        .try_into()
        .expect("valid identity");
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: id.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                Some(
                    cadmpeg_ir::scalar::FiniteVector::new([0.0, 2.0])
                        .expect("finite fixture range"),
                ),
                Some(
                    cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.002)
                        .expect("finite non-negative fixture tolerance"),
                ),
            ),
        });
    ir.geometry.coedges[0].pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(id)];
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        let pcurve = decoded
            .ir()
            .geometry
            .pcurves
            .iter()
            .find(|pcurve| {
                pcurve
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
                    == Some(0.002)
            })
            .expect("explicit line C2");
        assert_eq!(
            pcurve
                .parameter_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0.0, 2.0])
        );
        let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            panic!("line C2 must decode as NURBS");
        };
        assert_eq!(nurbs.degree(), 1);
    }
}

#[test]
fn rational_nurbs_surface_patch_round_trips_exact_boundaries() {
    let ir = rectangular_nurbs_patch();
    let expected_surface = ir.geometry.surfaces[0].geometry.clone();
    let expected_curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| curve.geometry.clone())
        .collect::<Vec<_>>();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{version:?}");
        assert_eq!(
            decoded.ir().geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Sheet,
            "{version:?}"
        );
        assert_eq!(decoded.ir().geometry.surfaces[0].geometry, expected_surface);
        assert_eq!(
            decoded
                .ir()
                .geometry
                .curves
                .iter()
                .map(|curve| curve.geometry.clone())
                .collect::<Vec<_>>(),
            expected_curves,
            "{version:?}"
        );
        assert_eq!(decoded.ir().geometry.pcurves.len(), 4, "{version:?}");
        assert!(decoded.ir().geometry.pcurves.iter().all(|pcurve| pcurve
            .fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
            == Some(0.001)));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn mixed_plane_and_nurbs_faces_round_trip_shared_edge() {
    let ir = mixed_plane_nurbs_sheet();
    let expected_surface = ir.geometry.surfaces[0].geometry.clone();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{version:?}");
        assert_eq!(
            decoded.ir().geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Sheet,
            "{version:?}"
        );
        assert_eq!(decoded.ir().geometry.faces.len(), 2, "{version:?}");
        assert_eq!(decoded.ir().geometry.surfaces[0].geometry, expected_surface);
        assert_eq!(
            decoded.ir().geometry.edges[1]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([30.0, 32.0])
        );
        let shared_uses = decoded
            .ir()
            .geometry
            .coedges
            .iter()
            .enumerate()
            .filter(|(_, coedge)| coedge.edge == decoded.ir().geometry.edges[1].id)
            .collect::<Vec<_>>();
        assert_eq!(shared_uses.len(), 2, "{version:?}");
        assert_ne!(shared_uses[0].1.sense, shared_uses[1].1.sense);
        assert_eq!(
            shared_uses[0].1.radial_next, shared_uses[1].1.id,
            "{version:?}"
        );
        assert_eq!(
            shared_uses[1].1.radial_next, shared_uses[0].1.id,
            "{version:?}"
        );
        assert_eq!(
            decoded
                .ir()
                .geometry
                .pcurves
                .iter()
                .filter(|pcurve| pcurve
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
                    == Some(0.001))
                .count(),
            4,
            "{version:?}"
        );
        cadmpeg_measure::test_support::round_trip::measures_agree(
            "mixed plane and NURBS sheet",
            &ir,
            decoded.ir(),
        )
        .expect("the round trip keeps its measured geometry");
        let planar_shared_pcurve = decoded
            .ir()
            .geometry
            .pcurves
            .iter()
            .find(|pcurve| {
                pcurve
                    .parameter_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
                    == Some([30.0, 32.0])
                    && pcurve
                        .fit_tolerance()
                        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
                        != Some(0.001)
            })
            .expect("generated planar shared-edge pcurve");
        assert!(matches!(
            planar_shared_pcurve.geometry,
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. }
        ));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn generally_trimmed_nurbs_face_round_trips_outer_loop_and_hole() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.25, 0.25, 0.0),
        Point3::new(3.5, 0.75, 0.0),
        Point3::new(2.75, 3.5, 0.0),
        Point3::new(0.5, 2.75, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(1.25, 1.25, 0.0),
            Point3::new(1.5, 2.25, 0.0),
            Point3::new(2.25, 1.5, 0.0),
        ],
    );
    make_planar_nurbs_trimmed_face(&mut ir);
    let domain = ir.geometry.edges[0].param_range().expect("fixture domain");
    let poles = [
        Point3::new(0.25, 0.25, 0.0),
        Point3::new(2.0, 0.25, 0.0),
        Point3::new(3.5, 0.75, 0.0),
    ];
    ir.geometry.curves[0].geometry =
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                2,
                vec![
                    domain[0], domain[0], domain[0], domain[1], domain[1], domain[1],
                ],
                poles.to_vec(),
                Some(vec![1.0, 0.8, 1.0]),
                false,
            )
            .expect("valid trimmed edge"),
        ));
    ir.geometry.pcurves[0].geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![
                domain[0], domain[0], domain[0], domain[1], domain[1], domain[1],
            ],
            poles
                .iter()
                .map(|point| cadmpeg_ir::math::Point2::new(point.x, point.y))
                .collect(),
            Some(vec![1.0, 0.8, 1.0]),
            false,
        )
        .expect("valid trimmed pcurve"),
    };
    let expected_surface = ir.geometry.surfaces[0].geometry.clone();
    let expected_curve = ir.geometry.curves[0].geometry.clone();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.surfaces[0].geometry, expected_surface);
        assert_eq!(decoded.ir().geometry.curves[0].geometry, expected_curve);
        assert_eq!(decoded.ir().geometry.loops.len(), 2, "{version:?}");
        assert_eq!(decoded.ir().geometry.pcurves.len(), 7, "{version:?}");
        assert!(decoded.ir().geometry.pcurves.iter().all(|pcurve| pcurve
            .fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
            == Some(0.0001)));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn nurbs_surface_patch_without_boundary_pcurves_omits_the_face_and_names_it() {
    let mut ir = rectangular_nurbs_patch();
    ir.geometry.pcurves.clear();
    for coedge in &mut ir.geometry.coedges {
        coedge.pcurves.clear();
    }
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let (decoded, losses) = super::written(&ir);
    assert!(decoded.geometry.bodies.is_empty());
    let omitted = crate::loss::RhinoLossCode::WriterRecordOmitted
        .kind()
        .to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&omitted)
            && loss.contains(&face)
            && loss.contains("has no pcurve on the face's NURBS surface")),
        "{losses:?}"
    );
    assert!(
        losses.iter().any(|loss| loss.starts_with(&omitted)
            && loss.contains(&body)
            && loss.contains("each of its faces is left out")),
        "{losses:?}"
    );
}

#[test]
fn admitted_degree_zero_nurbs_are_writer_limits() {
    use cadmpeg_ir::geometry::nurbs::{
        NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
    };

    let point = Point3::new(0.0, 0.0, 0.0);
    let curve = NurbsCurve::from_lanes(0, vec![0.0, 1.0], vec![point], None, false)
        .expect("degree-zero curves are admitted by the IR");
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(0, vec![0.0, 1.0], false),
        NurbsSurfaceAxis::new(0, vec![0.0, 1.0], false),
        NurbsSurfaceLanes::new(vec![vec![point]], None),
        false,
    )
    .expect("degree-zero surfaces are admitted by the IR");

    let curve_error = super::super::check_nurbs_curve("curve-1", &curve)
        .expect_err("Rhino requires positive NURBS degree");
    let surface_error = super::super::check_nurbs_surface("surface-1", &surface)
        .expect_err("Rhino requires positive NURBS degree");
    assert!(matches!(
        curve_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
    assert!(matches!(
        surface_error,
        cadmpeg_core::CodecError::NotImplemented(_)
    ));
}

fn large_domain_trim_finding(
    domain: [f64; 2],
    knots: Vec<f64>,
    control_points: Vec<Point3>,
    uv: Vec<cadmpeg_ir::math::Point2>,
) -> Option<String> {
    use crate::writer::{
        model::{WritableEdge, WritableEdgeCurve, WritablePcurve},
        trims::validate_trim,
    };
    use cadmpeg_ir::geometry::{
        nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes},
        pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs},
    };
    let curve = NurbsCurve::from_lanes(1, knots.clone(), control_points, None, false).unwrap();
    let pcurve = Pcurve {
        id: cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#large-domain").unwrap(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(1, knots, uv.clone(), None, false).unwrap(),
        },
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new(domain).expect("finite fixture range")),
            Some(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.001)
                    .expect("finite non-negative fixture tolerance"),
            ),
        ),
    };
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let source = cadmpeg_ir::examples::unit_cube().unwrap();
    let edge = WritableEdge {
        source: &source.geometry.edges[0],
        start: 0,
        end: 1,
        domain: domain.map(|value| {
            cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite fixture domain")
        }),
        curve_id: "large-domain",
        curve: WritableEdgeCurve::Nurbs(&curve),
        uses: vec![],
    };
    let explicit = WritablePcurve {
        source: &pcurve,
        payload: ([0; 16], vec![]),
        domain_extent_points: uv,
        domain,
        reversed: false,
    };
    validate_trim(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        super::trim_domain::nurbs_face(&surface),
        0.001,
        &edge,
        &std::cell::OnceCell::new(),
        [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)].map(super::trim_domain::exact_end),
        &explicit,
    )
    .unwrap()
}

#[test]
fn reversed_trim_reflects_interior_knots_without_domain_sum_overflow() {
    use cadmpeg_ir::math::Point2;
    let domain = [1e308, 1.4e308];
    let knots = vec![domain[0], domain[0], 1.2e308, domain[1], domain[1]];
    let finding = large_domain_trim_finding(
        domain,
        knots,
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        vec![
            Point2::new(1.0, 0.0),
            Point2::new(0.5, 0.0),
            Point2::new(0.0, 0.0),
        ],
    );
    assert_eq!(finding, None);
}

#[test]
fn numerical_ranges_trim_sampling_avoids_wide_domain_subtraction() {
    use cadmpeg_ir::math::Point2;
    let domain = [-1e308, 1e308];
    let knots = vec![domain[0], domain[0], domain[1], domain[1]];
    let finding = large_domain_trim_finding(
        domain,
        knots,
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        vec![Point2::new(1.0, 0.0), Point2::new(0.0, 0.0)],
    );
    assert_eq!(finding, None);
}

#[test]
fn writer_regenerates_mismatched_stored_pcurve_on_plane_face() {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::math::Point2;

    let mut ir = explicit_nurbs_pcurve_sheet(false);
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
            vec![
                Point2::new(1.5, 0.0),
                Point2::new(1.75, 0.5),
                Point2::new(1.5, 1.0),
            ],
            Some(vec![1.0, 0.75, 1.0]),
            false,
        )
        .expect("shifted pcurve"),
    };
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 1, "{losses:#?}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.starts_with("export/record.invalid")),
        "expected mismatched plane pcurve to be regenerated cleanly, got {losses:#?}"
    );
}

#[test]
fn writer_regenerates_mismatched_stored_pcurve_on_nurbs_face() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point2;

    let mut ir = explicit_nurbs_pcurve_sheet(false);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .expect("planar NURBS patch"),
    ));
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
            vec![
                Point2::new(1.5, 0.0),
                Point2::new(1.75, 0.5),
                Point2::new(1.5, 1.0),
            ],
            Some(vec![1.0, 0.75, 1.0]),
            false,
        )
        .expect("shifted pcurve"),
    };
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 1, "{losses:#?}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.starts_with("export/record.invalid")),
        "expected mismatched NURBS pcurve to be regenerated cleanly, got {losses:#?}"
    );
}
