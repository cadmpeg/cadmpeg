// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;

use cadmpeg_ir::geometry::blends::{
    RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::Vector3;

mod cylinder_limits;
mod ruled_windows;
mod sphere_stations;
mod spline_stations;

fn cylinder_section() -> ProceduralSurfaceDefinition {
    let derivative = |z| RollingBallJetDerivative {
        first_limit: Vector3::new(0.0, 0.0, z),
        second_limit: Vector3::new(0.0, 0.0, z),
        center: Vector3::new(0.0, 0.0, z),
        angle: 0.0,
    };
    let stations = [0.0, 1.0].map(|z| RollingBallJetStation {
        knot: z,
        multiplicity: 6,
        site: RollingBallJetSite {
            first_limit: Point3::new(2.0, 0.0, z),
            second_limit: Point3::new(0.0, 2.0, z),
            center: Point3::new(0.0, 0.0, z),
            angle: std::f64::consts::FRAC_PI_2,
            first_derivative: derivative(1.0),
            second_derivative: derivative(0.0),
        },
    });
    ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::try_new(5, stations.to_vec()).expect("quarter-cylinder jet"),
    )
}

fn sheet(definition: &ProceduralSurfaceDefinition, v_min: f64) -> DecodedFace<'_> {
    let corners = [[0.2, v_min], [0.8, v_min], [0.8, 0.5], [0.2, 0.5]];
    let trims = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            Trim {
                edge: 10 + i,
                source: 10 + i,
                vertices: [i, j],
                pcurve: line_pcurve([0.0, 1.0], [corners[i], corners[j]])
                    .expect("trim")
                    .into(),
                range: [0.0, 1.0],
                mapped_range: None,
                affine_map: false,
                spline_range: None,
                stations: [Some(0.0), Some(1.0)],
                primary_stations: [None, None],
                sphere_circle: None,
                alternate_line: None,
                bound_origin_alternative: false,
                symmetric_line: false,
                map_encoding: None,
                inferred_accuracy: None,
            }
        })
        .collect();
    DecodedFace {
        face_pos: 20,
        member: Member {
            body: (0, 1),
            forward: true,
        },
        carrier: Carrier::RollingBall(definition, 1.0),
        outer: Ring {
            trims,
            bounds: None,
        },
        inner: vec![],
        failed_sites: BTreeMap::new(),
        alternate_lines_bounded: std::cell::Cell::new(false),
    }
}

fn transfer(patch: Patch) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::admission::FamilyEntityAdmission;
    use cadmpeg_ir::annotations::AnnotationBuilder;
    let mut ir = CadIr::empty();
    let mut notes = LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        super::super::super::transfer::append(
            &mut ir,
            &mut AnnotationBuilder::new(),
            vec![patch],
            &mut notes,
            &mut FamilyEntityAdmission::new(ctx),
            &super::super::super::roster::BodyRoots::new(),
            (0, 0),
        )
    })
    .expect("transfer recovered patch");
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let validation =
        cadmpeg_check::validate::validate_neutral(&ir).expect("validate cylinder patch");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    (ir, notes.take_notes())
}

#[test]
fn rolling_extension_recovers_and_reports_a_bounded_cylindrical_strip() {
    let definition = cylinder_section();
    let face = sheet(&definition, -0.0015);
    let patch = face
        .recover_rolling_boundary(None)
        .expect("bounded extension");
    let expected_gap = 4.0 * (0.0015 * std::f64::consts::FRAC_PI_2 / 2.0).sin();
    assert!((patch.recovery.rolling_extension_mm - expected_gap).abs() < 1.0e-9);
    let (ir, notes) = transfer(patch);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 4);
    let note = notes
        .iter()
        .find(|note| note.code.local_code() == "geometry.rolling-sheet-extended")
        .expect("rolling extension loss");
    assert!(note.message.contains("1 emitted sheet faces"));
    assert!(note.message.contains("0.004712388 mm"));
    assert!(notes
        .iter()
        .any(|note| note.code.local_code() == "geometry.sheet-surface-fitted"));
}

#[test]
fn rolling_extension_rejects_physical_and_transverse_overruns() {
    let definition = cylinder_section();
    for v_min in [-0.002, -0.02] {
        assert!(sheet(&definition, v_min)
            .recover_rolling_boundary(None)
            .is_none());
    }
}

#[test]
fn spline_trims_share_the_lifted_edges_clamped_chart() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1000.0, 0.0)],
                vec![
                    Point3::new(1000.0, 0.0, 0.0),
                    Point3::new(1000.0, 1000.0, 0.0),
                ],
            ],
            None,
        ),
        false,
    )
    .expect("planar tensor");
    let definition = cylinder_section();
    for (axis, native_bound) in [(0, None), (1, None), (1, Some(0.01))] {
        let mut face = sheet(&definition, -5.0e-6);
        face.carrier = Carrier::CachedTensor(&surface);
        for trim in &mut face.outer.trims {
            trim.mapped_range = Some([0.0, 1.0]);
            trim.inferred_accuracy = native_bound.map(|bound_mm| InferredEdgeAccuracy {
                stations: [None; 2],
                source: 1,
                bound_mm,
            });
            let points = [0.0, 1.0].map(|t| {
                let mut uv = trim.uv(t).expect("trim endpoint");
                if trim.edge != 10 {
                    uv[1] = uv[1].max(0.0);
                }
                if axis == 0 {
                    uv.swap(0, 1);
                }
                Point2::new(uv[0], uv[1])
            });
            trim.pcurve = TrimCurve::from(PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    points.to_vec(),
                    None,
                    false,
                )
                .expect("spline trim"),
            });
        }
        let original_pcurve = PcurveGeometry::clone(&face.outer.trims[0].pcurve);
        let patch = fit_ring(
            &face.carrier,
            face.face_pos,
            face.member,
            face.outer.trims,
            &RingFit {
                vertices: None,
                shared_surface: None,
                transverse_recovery: TransverseRecovery::None,
                bounds: None,
                sites: RefCell::default(),
                alternate_bounded: std::cell::Cell::new(false),
            },
            false,
        )
        .expect("clamped spline ring");
        if native_bound.is_some() {
            assert_eq!(
                patch
                    .sides
                    .iter()
                    .find(|side| side.edge == 10)
                    .expect("bottom edge")
                    .pcurve,
                original_pcurve
            );
        }
        for side in &patch.sides {
            for step in 0..=32 {
                let t = f64::from(step) / 32.0;
                let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &side.pcurve, t)
                    .expect("pcurve point")
                    .get();
                if native_bound.is_none() {
                    assert!(uv.u >= 0.0 && uv.u <= 1.0 && uv.v >= 0.0 && uv.v <= 1.0);
                }
                let point = eval::decode::surface_point(
                    EvaluationAdmission::Standard,
                    &patch.surface,
                    uv.u,
                    uv.v,
                )
                .expect("lifted point")
                .get();
                assert!(
                    point.distance(curve_point(&side.curve, t).expect("edge point"))
                        <= GAP_MM + native_bound.unwrap_or(0.0)
                );
            }
        }
        transfer(patch);
    }
}

#[test]
fn bounded_plane_chart_omits_loss_when_closed_outer_loop_is_enclosed() {
    let definition = cylinder_section();
    let mut face = sheet(&definition, 0.1);
    let mut bytes = vec![0xd4, 0xa0];
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, -1.0, -4.0, 4.0, -6.0, 6.0] {
        bytes.extend(value.to_le_bytes());
    }
    face.carrier = Carrier::Plane(
        super::super::super::sheet_carrier::SpatialPlane::read(&bytes).expect("bounded plane"),
    );
    let patch = face.patch(None).expect("planar ring");
    assert_eq!(patch.recovery.untransferred_plane_bounds, None);
    let edges = patch.sides.iter().map(|side| (side.edge, side)).collect();
    let reused = face
        .recover_from_shell_edges(&edges, &mut crate::nurbs::LaneRefusals::new())
        .expect("established planar edges");
    assert_eq!(reused.recovery.untransferred_plane_bounds, None);
    for candidate in [patch, reused] {
        let (ir, notes) = transfer(candidate);
        assert_eq!(ir.geometry.faces.len(), 1);
        assert!(notes
            .iter()
            .all(|note| note.code.local_code() != "geometry.plane-bounds-not-transferred"));
    }
}

#[test]
fn offset_construction_recovers_trims_outside_the_cache_window() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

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
    .expect("planar construction surface");
    let definition = cylinder_section();
    for distance in [-0.25, 0.25] {
        let mut face = sheet(&definition, 0.2);
        face.carrier = Carrier::OffsetTensor(&surface, [[0.0, 1.0], [0.0, 0.1]], distance);
        assert!(face
            .outer
            .patch(&face.carrier, face.face_pos, face.member, None, None, None)
            .is_none());
        let patch = face
            .patch(None)
            .expect("offset construction covers the trim");
        assert_eq!(patch.sides.len(), 4);
        let corners = [[0.2, 0.2], [0.8, 0.2], [0.8, 0.5], [0.2, 0.5]];
        for side in patch.sides {
            for (vertex, point) in side.vertices {
                let [u, v] = corners[vertex];
                assert!(point.distance(Point3::new(u, v, distance)) <= GAP_MM);
            }
        }
        let face = DecodedFace {
            outer: Ring {
                bounds: Some(RingBounds {
                    chart: [[0.2, 0.8], [0.2, 0.5]],
                    model: [[0.2, 0.8], [0.2, 0.5], [distance + 1.0, distance + 2.0]],
                }),
                ..face.outer
            },
            ..face
        };
        assert!(face.patch(None).is_none());
    }
}

#[test]
fn repeated_implicit_line_direction_preserves_native_endpoint_stations() {
    let definition = cylinder_section();
    let mut face = sheet(&definition, 0.2);
    let corners = [[0.2, 0.2], [0.8, 0.2], [0.8, 0.203], [0.8, 0.5], [0.2, 0.5]];
    let mut trims = Vec::new();
    for i in 0..corners.len() {
        let j = (i + 1) % corners.len();
        let mut trim = face.outer.trims[0].clone();
        trim.edge = 10 + i;
        trim.source = 10 + i;
        trim.vertices = [i, j];
        trim.pcurve = line_pcurve([0.0, 1.0], [corners[i], corners[j]])
            .expect("ring side")
            .into();
        if i == 1 || i == 2 {
            trim.source = 11;
            trim.symmetric_line = true;
            trim.pcurve = line_pcurve([0.0, 1.0], [corners[1], corners[3]])
                .expect("implicit line")
                .into();
            trim.alternate_line = Some(line_geometry([corners[3], corners[1]]).expect("reverse"));
            trim.stations = if i == 1 {
                [Some(1.0), Some(0.99)]
            } else {
                [Some(0.99), Some(0.0)]
            };
            trim.mapped_range = Some(if i == 1 { [0.99, 1.0] } else { [0.0, 0.99] });
        }
        trims.push(trim);
    }
    face.outer.trims = trims;
    let patch = face.patch(None).expect("station-consistent ring");
    for side in patch.sides {
        for (vertex, point) in side.vertices {
            let expected = face
                .carrier
                .evaluate(corners[vertex])
                .expect("native corner");
            assert!(point.distance(expected) <= GAP_MM);
        }
    }
}

#[test]
fn mapped_edge_intervals_locate_a_collinear_ring_vertex() {
    for explicit_joint in [false, true] {
        let mut bytes = vec![0x84, 0x00];
        for value in [
            0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 5.0, -1.0, 3.0,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        let carrier = Carrier::Plane(SpatialPlane::read(&bytes).expect("plane chart"));
        let corners = [[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]];
        let definition = cylinder_section();
        let template = sheet(&definition, 0.1).outer.trims.remove(0);
        let mut trims = Vec::new();
        for i in 0..corners.len() {
            let j = (i + 1) % corners.len();
            let mut trim = template.clone();
            trim.edge = i;
            trim.source = i;
            trim.vertices = [i, j];
            trim.pcurve =
                PcurveGeometry::Line(line_geometry([corners[i], corners[j]]).expect("edge chart"))
                    .into();
            trim.stations = [Some(0.0), Some(1.0)];
            if i < 2 {
                let endpoints = if i == 0 {
                    [[0.0, 0.0], [3.0, 0.0]]
                } else {
                    [[1.0, 0.0], [4.0, 0.0]]
                };
                trim.pcurve =
                    PcurveGeometry::Line(line_geometry(endpoints).expect("basis line")).into();
                trim.mapped_range = Some(if i == 0 {
                    [0.0, 2.0 / 3.0]
                } else {
                    [1.0 / 3.0, 1.0]
                });
                trim.stations = if i == 0 {
                    [Some(0.0), explicit_joint.then_some(1.0 / 3.0)]
                } else {
                    [Some(0.0), Some(1.0)]
                };
            }
            trims.push(trim);
        }
        let patch = fit(
            &carrier,
            20,
            Member {
                body: (0, 1),
                forward: true,
            },
            &trims,
            &RingFit {
                vertices: None,
                shared_surface: None,
                transverse_recovery: TransverseRecovery::None,
                bounds: None,
                sites: RefCell::default(),
                alternate_bounded: std::cell::Cell::new(false),
            },
        )
        .expect("mapped collinear boundary");
        for side in patch.sides {
            for (vertex, point) in side.vertices {
                let [mut x, y] = corners[vertex];
                if explicit_joint && vertex == 1 {
                    x = 1.0;
                }
                assert!(point.distance(Point3::new(x, y, 0.0)) <= GAP_MM);
            }
        }
    }
}

#[test]
fn five_alternate_lines_report_reached_bound() {
    let mut bytes = vec![0x84, 0x00];
    for value in [
        0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 5.0, -1.0, 5.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    let carrier = Carrier::Plane(SpatialPlane::read(&bytes).expect("plane chart"));
    let definition = cylinder_section();
    let mut face = sheet(&definition, 0.1);
    face.carrier = carrier;
    let template = face.outer.trims[0].clone();
    let corners = [[0.0, 0.0], [1.0, 0.0], [2.0, 1.0], [1.0, 2.0], [0.0, 1.0]];
    let mut trims = Vec::new();
    for i in 0..corners.len() {
        let j = (i + 1) % corners.len();
        let mut trim = template.clone();
        trim.edge = i;
        trim.source = i;
        trim.vertices = [i, j];
        trim.pcurve = line_pcurve(
            [0.0, 1.0],
            [corners[i], [corners[j][0] + 5.0, corners[j][1]]],
        )
        .expect("unmatched primary line")
        .into();
        trim.alternate_line = Some(line_geometry([corners[i], corners[j]]).expect("alternate"));
        trim.symmetric_line = false;
        trim.stations = [Some(0.0), Some(1.0)];
        trims.push(trim);
    }
    face.outer.trims = trims;
    assert!(face.patch(None).is_none());
    assert!(face.take_alternate_lines_bounded());
}

#[test]
fn planar_split_needs_one_nearby_endpoint_pair_or_a_projectable_station() {
    let definition = cylinder_section();
    let template = sheet(&definition, 0.1).outer.trims.remove(0);
    let line = |lo, hi| Trim {
        pcurve: PcurveGeometry::Line(line_geometry([[lo, 0.], [hi, 0.]]).expect("line")).into(),
        ..template.clone()
    };
    let recover = |a: &Trim, b: &Trim, sites| {
        joint_recovery::planar_split([a, b], sites, |[x, y]| Some(Point3::new(x, y, 0.)))
    };
    let a = line(0., 1.);
    assert_eq!(
        recover(&a, &line(1. + 1.5 * GAP_MM, 2.), [None; 2]),
        Some([1., 0.])
    );
    assert!(recover(&a, &line(1. + 3. * GAP_MM, 2.), [None; 2]).is_none());
    assert!(recover(&a, &a, [None; 2]).is_none());
    let [s, t] = recover(&a, &line(0., 2.), [Some(0.5), None]).expect("station");
    assert!((s - 0.5).abs() < 1.0e-9 && (t - 0.25).abs() < 1.0e-9);
}
