// SPDX-License-Identifier: Apache-2.0
use super::{
    bounded_pcurve_range, edge_endpoint_uses, normalize_occt_curve_range,
    normalize_pcurve_parameter_range, pcurve_geometry, polygon_parameters,
    select_exact_curve_representation, select_pcurve_representation,
    unique_fallback_polygon_representation, Located, Locations, PcurveSelection,
};
use crate::{
    surface_parameter_affine, Tables, TextCurve, TextCurve2d, TextEdgeRepresentation,
    TextOrientation, TextPolygon3d, TextPolygonOnTriangulation, TextShapeUse, TextSurface,
    TextTShapes,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Coedge, Sense};
use cadmpeg_ir::transform::Transform;

const EPS_RANGE_PAD: f64 = 1.0e-11;

fn admitted_range(values: [f64; 2]) -> [FiniteReal; 2] {
    values.map(|value| FiniteReal::new(value).expect("finite test endpoint"))
}

fn raw_range(values: [FiniteReal; 2]) -> [f64; 2] {
    values.map(FiniteReal::get)
}

#[test]
fn endpoint_selection_requires_unique_oriented_direct_children() {
    let children = [
        TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 2,
            orientation: TextOrientation::Internal,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 4,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 5,
            orientation: TextOrientation::External,
            location: 0.into(),
        },
    ];
    let (start, end) = edge_endpoint_uses(9, &children).expect("endpoint uses");
    assert_eq!(start.shape, 1);
    assert_eq!(end.shape, 4);

    let closed = [
        TextShapeUse {
            shape: 7,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 7,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
    ];
    let (start, end) = edge_endpoint_uses(9, &closed).expect("closed edge endpoints");
    assert_eq!(start.shape, end.shape);

    assert!(matches!(
        edge_endpoint_uses(9, &children[..2]),
        Err(CodecError::Malformed(_))
    ));
    let duplicate_forward = [
        children[0].clone(),
        TextShapeUse {
            shape: 3,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        children[2].clone(),
    ];
    assert!(matches!(
        edge_endpoint_uses(9, &duplicate_forward),
        Err(CodecError::Malformed(_))
    ));
    let duplicate_reversed = [
        children[0].clone(),
        children[2].clone(),
        TextShapeUse {
            shape: 5,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
    ];
    assert!(matches!(
        edge_endpoint_uses(9, &duplicate_reversed),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn edge_representation_selection_follows_family_rules() {
    let representation = |kind, primary| match kind {
        1 => TextEdgeRepresentation::Curve3d {
            curve: primary,
            location: 0,
            parameter_range: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
        },
        2 => TextEdgeRepresentation::Pcurve {
            curve: primary,
            surface: 0,
            location: 0,
            parameter_range: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
            uv_endpoints: None,
        },
        5 => TextEdgeRepresentation::Polygon3d {
            polygon: primary,
            location: 0,
        },
        6 => TextEdgeRepresentation::PolygonOnTriangulation {
            polygon: primary,
            triangulation: 0,
            location: 0,
        },
        _ => panic!("test helper kind {kind}"),
    };
    let point = |x, y, z| cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let vector = |x, y, z| cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(x, y, z)).unwrap();
    let curves = [
        TextCurve::Line {
            origin: point(0.0, 0.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
        TextCurve::Line {
            origin: point(0.0, 0.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
        TextCurve::Line {
            origin: point(0.0, 1.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
    ];
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &curves,
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &TextTShapes::default(),
        triangulations: &[],
        roots: &[],
    };
    let equivalent_exact = [representation(1, 1), representation(1, 2)];
    let selected = select_exact_curve_representation(7, &equivalent_exact, &tables)
        .expect("equivalent exact curves")
        .expect("exact curve");
    assert_eq!(selected.0, 0);

    let distinct_exact = [representation(1, 1), representation(1, 3)];
    assert!(matches!(
        select_exact_curve_representation(7, &distinct_exact, &tables),
        Err(CodecError::Malformed(_))
    ));

    let fallback = [representation(5, 1), representation(6, 1)];
    assert!(matches!(
        unique_fallback_polygon_representation(7, &fallback),
        Err(CodecError::Malformed(_))
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
    let locations = Locations::new(&ctx, tables).unwrap();
    let matching_pcurves = [representation(2, 1), representation(2, 1)];
    let selected = select_pcurve_representation(
        &matching_pcurves,
        &tables,
        &locations,
        Located::identity(),
        0,
        Located::identity(),
    )
    .unwrap();
    assert!(matches!(selected, PcurveSelection::Selected(1, _)));

    let exact_precedes_polygon = [representation(5, 1), representation(1, 1)];
    let selected = select_exact_curve_representation(7, &exact_precedes_polygon, &tables)
        .expect("exact curve after polygon")
        .expect("exact curve");
    assert_eq!(selected.0, 1);
}

#[test]
fn periodic_ranges_wrap_the_start_and_preserve_the_sweep() {
    let geometry = cadmpeg_test_support::model::xy_circle(1.0);
    let [start, end] = normalize_occt_curve_range(
        &geometry,
        Some(admitted_range([-1.0e-15, std::f64::consts::FRAC_PI_2])),
    )
    .expect("periodic range");
    assert_eq!(start.get(), 0.0);
    assert!((end.get() - start.get() - (std::f64::consts::FRAC_PI_2 + 1.0e-15)).abs() < 1.0e-15);
}

#[test]
fn periodic_range_keeps_finite_endpoints_when_its_width_overflows() {
    let geometry = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("finite circle"),
    );
    assert_eq!(
        normalize_occt_curve_range(&geometry, Some(admitted_range([-f64::MAX, f64::MAX])))
            .map(raw_range),
        Some([-f64::MAX, f64::MAX])
    );
}

#[test]
fn collapsed_pcurve_ranges_are_unbounded() {
    assert_eq!(bounded_pcurve_range(Some(admitted_range([2.0, 2.0]))), None);
    assert_eq!(
        bounded_pcurve_range(Some(admitted_range([1.0, 3.0]))).map(raw_range),
        Some([1.0, 3.0])
    );
}

#[test]
fn adjacent_pcurve_domain_rounding_is_canonicalized() {
    let geometry = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![2.0, 2.0, 4.0, 4.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };

    assert_eq!(
        normalize_pcurve_parameter_range(
            &geometry,
            Some(admitted_range([2.0 - EPS_RANGE_PAD, 4.0 + EPS_RANGE_PAD]))
        )
        .map(raw_range),
        Some([2.0, 4.0])
    );
    assert_eq!(
        normalize_pcurve_parameter_range(&geometry, Some(admitted_range([1.0, 5.0])))
            .map(raw_range),
        Some([1.0, 5.0])
    );
}

#[test]
fn indirect_analytic_frames_reverse_the_pcurve_u_parameter() {
    let origin = cadmpeg_ir::scalar::FinitePoint3::ZERO;
    let axis = cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let reference = cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let surface = TextSurface::Sphere {
        center: origin,
        axis,
        ref_direction: reference,
        radius: cadmpeg_ir::scalar::FiniteReal::ONE,
        u_reversed: true,
    };
    let affine = surface_parameter_affine(&surface);
    assert_eq!(affine.u_scale, -1.0);
    assert_eq!(affine.v_scale, 1.0);

    let cone = TextSurface::Cone {
        origin,
        axis,
        ref_direction: reference,
        radius: cadmpeg_ir::scalar::FiniteReal::ONE,
        half_angle: cadmpeg_ir::scalar::FiniteReal::new(std::f64::consts::FRAC_PI_3).unwrap(),
        u_reversed: true,
    };
    let affine = surface_parameter_affine(&cone);
    assert_eq!(affine.u_scale, -1.0);
    assert!((affine.v_scale - 0.5).abs() < 1.0e-15);

    let trimmed = TextSurface::Trimmed {
        parameter_ranges: [[2.0, 3.0], [4.0, 8.0]]
            .map(|range| range.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap())),
        basis: crate::NestedSurface::try_new(cone).expect("one inline basis is admitted"),
    };
    let affine = surface_parameter_affine(&trimmed);
    assert_eq!(affine.u_scale, 1.0);
    assert_eq!(affine.u_offset, -2.0);
    assert!((affine.v_scale - 0.5).abs() < 1.0e-15);
    assert!((affine.v_offset + 2.0).abs() < 1.0e-15);
}

#[test]
fn refuses_a_pcurve_weight_lane_shorter_than_its_pole_lane() {
    let record = TextCurve2d::Nurbs(crate::NurbsCurve2d {
        degree: 1,
        knots: [0.0, 0.0, 1.0, 1.0]
            .map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap())
            .to_vec(),
        control_points: vec![
            cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.0, 0.0)).unwrap(),
            cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(1.0, 0.0)).unwrap(),
        ],
        weights: Some(vec![cadmpeg_ir::scalar::FiniteReal::ONE]),
        periodic: false,
    });
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("test decode context");
    let error = pcurve_geometry(&ctx, &record).expect_err("a short weight lane is refused");
    let reported = cadmpeg_core::CodecError::from(error);
    let cadmpeg_core::CodecError::Malformed(message) = &reported else {
        panic!("expected a malformed refusal, got {reported:?}");
    };
    assert!(
        message.contains("pole(s) against"),
        "refusal states both lane counts: {message}"
    );
}

#[test]
fn numerical_followup_similarity_and_normalization_are_scale_independent() {
    for a in [1.0, 1e-6, 1e-200, 1e200] {
        let shear = Transform::affine([
            [a, 0.5 * a, 0., 0.],
            [0., 0.75_f64.sqrt() * a, 0., 0.],
            [0., 0., a, 0.],
        ])
        .unwrap();
        assert!(super::uniform_scale(shear).is_err());
        let similarity =
            Transform::affine([[a, 0., 0., 0.], [0., a, 0., 0.], [0., 0., a, 0.]]).unwrap();
        assert_eq!(super::uniform_scale(similarity).unwrap().get(), a);
    }
}

#[test]
fn numerical_ranges_parabola_range_avoids_doubled_focal_overflow() {
    for focal in [1e-200, 1.0, 1e308] {
        let geometry = SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                focal,
            )
            .unwrap(),
        );
        assert_eq!(
            normalize_occt_curve_range(&geometry, Some(admitted_range([-focal, focal])))
                .map(raw_range),
            Some([-0.5, 0.5])
        );
    }
}

const SMALL_PCURVE_DOMAIN: f64 = 1.0e-10;
#[test]
fn numerical_seventh_pcurve_snapping_preserves_distinct_endpoints() {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::math::Point2;
    for domain in [[0.0, SMALL_PCURVE_DOMAIN], [1.0e8, 1.0e8 + 0.01]] {
        let nurbs = PcurveNurbs::new(
            1,
            vec![domain[0], domain[0], domain[1], domain[1]],
            PcurveNurbsPoles::from_lanes(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)], None)
                .unwrap(),
            false,
        )
        .unwrap();
        let geometry = PcurveGeometry::Nurbs { nurbs };
        assert_eq!(
            normalize_pcurve_parameter_range(&geometry, Some(admitted_range(domain)))
                .map(raw_range),
            Some(domain)
        );
        let reversed = [domain[1], domain[0]];
        assert_eq!(
            normalize_pcurve_parameter_range(&geometry, Some(admitted_range(reversed)))
                .map(raw_range),
            Some(reversed)
        );
    }
}

#[test]
fn non_boundary_edges_use_boundary_incidence_from_other_shells() {
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::Shell;

    let edge = EdgeId::mint("fcstd:test:edge#shared").unwrap();
    let coedge = CoedgeId::mint("fcstd:test:coedge#boundary").unwrap();
    let mut shells = vec![Shell::with_members(
        ShellId::mint("fcstd:test:shell#wire-owner").unwrap(),
        RegionId::mint("fcstd:test:region#region").unwrap(),
        vec![edge.clone()],
        Vec::new(),
    )];
    let coedges = vec![Coedge::new(
        coedge.clone(),
        LoopId::mint("fcstd:test:loop#other-shell").unwrap(),
        edge,
        coedge,
        Sense::Forward,
    )];
    let mut losses = Vec::new();
    let profile = crate::tests::test_profile();
    super::retain_wire_owners(&mut shells, &coedges, &profile, &mut losses);
    assert_eq!(shells[0].wire_edges().count(), 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.to_string(),
        "brep/topology.wire-ownership-retained"
    );
}

fn transfer_text_brep(text: &str) -> cadmpeg_ir::document::CadIr {
    let (facts, version) = crate::parse_text(text.as_bytes()).expect("parse text brep");
    let shape_payload = crate::ShapePayload::Text { version, facts };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let payload = crate::BrepPayloadRef {
        id: "test-payload",
        property: "test-property",
        payload: &shape_payload,
    };
    super::transfer(
        &ctx,
        &mut ir,
        payload,
        "test-object",
        &crate::tests::test_profile(),
        &mut losses,
    )
    .expect("transfer text brep");
    ir
}

#[test]
fn polygon_pair_edge_emits_no_orphan_curve() {
    let text = "CASCADE Topology V1, (c) Matra-Datavision\n\
Locations 0\n\
Curve2ds 0\n\
Curves 0\n\
Polygon3D 0\n\
PolygonOnTriangulations 2\n\
2 1 2 p 0.1 0\n\
2 2 3 p 0.1 0\n\
Surfaces 0\n\
Triangulations 1\n\
3 1 0 0.01 0 0 0 1 0 0 0 1 0 1 2 3\n\
TShapes 3\n\
Ve 0.001 0 0 0 0 0 1001000 *\n\
Ve 0.001 1 0 0 0 0 1001000 *\n\
Ed 0.001 1 1 0 7 1 2 1 0 0 1001000 +3 0 -2 0 *\n\
+1 0 *";
    let ir = transfer_text_brep(text);
    let referenced: std::collections::HashSet<&str> = ir
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.curve().map(cadmpeg_ir::ids::CurveId::as_str))
        .chain(
            ir.geometry
                .coedges
                .iter()
                .filter_map(|coedge| coedge.use_curve.as_ref().map(|u| u.curve.as_str())),
        )
        .collect();
    let orphans: Vec<&str> = ir
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.as_str())
        .filter(|id| !referenced.contains(id))
        .collect();
    assert!(
        orphans.is_empty(),
        "expected no orphan curves from PolygonPair edge, found: {orphans:?}"
    );
}

#[test]
fn reflected_triangulation_face_polygonal_surface_matches_placed_winding() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::tessellation::TessellationMesh;
    let text = "CASCADE Topology V1, (c) Matra-Datavision\n\
Locations 1\n\
1 -1 0 0 0 0 1 0 0 0 0 1 0\n\
Curve2ds 0\n\
Curves 0\n\
Polygon3D 0\n\
PolygonOnTriangulations 0\n\
Surfaces 0\n\
Triangulations 1\n\
3 1 0 0.01 0 0 0 1 0 0 0 1 0 1 2 3\n\
TShapes 2\n\
Fa 0 0.001 0 0 2 1 1001000 *\n\
Sh 1001000 +2 1 *\n\
+1 0 *";
    let ir = transfer_text_brep(text);
    assert_eq!(ir.model.tessellations.len(), 1);
    let TessellationMesh::List {
        triangles: placed_tris,
        ..
    } = ir.model.tessellations[0].mesh()
    else {
        panic!("expected list tessellation");
    };
    assert_eq!(
        placed_tris.as_slice(),
        &[[0, 2, 1]],
        "reflection must flip placed tessellation winding"
    );
    let polygonal = ir
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Polygonal(poly)) => Some(poly),
            _ => None,
        })
        .expect("expected PolygonalSurface for triangulation-only face");
    assert_eq!(
        polygonal.triangles(),
        placed_tris.as_slice(),
        "PolygonalSurface triangle winding must match placed Tessellation winding on reflection"
    );
}

#[test]
fn polygon_parameters_reports_invalid_indices_as_malformed() {
    let deflection = cadmpeg_ir::scalar::NonNegativeReal::from_finite(FiniteReal::ZERO)
        .expect("zero deflection");
    let params = admitted_range([0.0, 1.0]).to_vec();
    let polygons3d = [
        TextPolygon3d {
            deflection,
            nodes: Vec::new(),
            parameters: None,
        },
        TextPolygon3d {
            deflection,
            nodes: Vec::new(),
            parameters: Some(params.clone()),
        },
    ];
    let polygons_on_triangulations = [TextPolygonOnTriangulation {
        nodes: Vec::new(),
        deflection,
        parameters: Some(params.clone()),
    }];
    let shapes = TextTShapes::default();
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &polygons3d,
        polygons_on_triangulations: &polygons_on_triangulations,
        tshapes: &shapes,
        triangulations: &[],
        roots: &[],
    };
    for invalid in [
        TextEdgeRepresentation::Polygon3d {
            polygon: 0,
            location: 0,
        },
        TextEdgeRepresentation::Polygon3d {
            polygon: 3,
            location: 0,
        },
        TextEdgeRepresentation::PolygonOnTriangulation {
            polygon: 0,
            triangulation: 1,
            location: 0,
        },
        TextEdgeRepresentation::PolygonOnTriangulation {
            polygon: 2,
            triangulation: 1,
            location: 0,
        },
        TextEdgeRepresentation::PolygonPair {
            polygons: [0, 1],
            triangulation: 1,
            location: 0,
        },
        TextEdgeRepresentation::PolygonPair {
            polygons: [2, 1],
            triangulation: 1,
            location: 0,
        },
    ] {
        assert!(
            matches!(
                polygon_parameters(tables, &invalid),
                Err(CodecError::Malformed(_))
            ),
            "{invalid:?}"
        );
    }
    assert_eq!(
        polygon_parameters(
            tables,
            &TextEdgeRepresentation::Polygon3d {
                polygon: 1,
                location: 0,
            }
        )
        .expect("absent parameters"),
        None
    );
    assert_eq!(
        polygon_parameters(
            tables,
            &TextEdgeRepresentation::Polygon3d {
                polygon: 2,
                location: 0,
            }
        )
        .expect("3d parameters"),
        Some(params.as_slice())
    );
    assert_eq!(
        polygon_parameters(
            tables,
            &TextEdgeRepresentation::PolygonOnTriangulation {
                polygon: 1,
                triangulation: 1,
                location: 0,
            }
        )
        .expect("triangulation parameters"),
        Some(params.as_slice())
    );
    assert_eq!(
        polygon_parameters(
            tables,
            &TextEdgeRepresentation::Curve3d {
                curve: 1,
                location: 0,
                parameter_range: admitted_range([0.0, 1.0]),
            }
        )
        .expect("non-polygon"),
        None
    );
}

#[test]
fn pcurve_ids_are_minted_once_and_only_for_referenced_coedges() {
    use std::cell::Cell;

    thread_local! {
        static PCURVE_ID_CALLS: Cell<usize> = const { Cell::new(0) };
    }
    fn counting_model_id(kind: &str, parent: &str, child: &str) -> String {
        if kind == "pcurve" {
            PCURVE_ID_CALLS.with(|calls| calls.set(calls.get() + 1));
        }
        crate::tests::test_model_id(kind, parent, child)
    }

    let text = "CASCADE Topology V1, (c) Matra-Datavision\n\
Locations 0\n\
Curve2ds 3\n\
1 0 0 1 0\n\
1 0 1 1 0\n\
1 0 0 0 0\n\
Curves 1\n\
1 0 0 0 1 0 0\n\
Polygon3D 0\n\
PolygonOnTriangulations 0\n\
Surfaces 2\n\
1 0 0 0 0 0 1 1 0 0 0 1 0\n\
1 0 0 1 0 0 1 1 0 0 0 1 0\n\
Triangulations 0\n\
TShapes 8\n\
Ve 0.001 0 0 0 0 0 1001000 *\n\
Ve 0.001 1 0 0 0 0 1001000 *\n\
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 2 2 2 0 0 1 2 3 2 0 0 1 0 1001000 +8 0 -7 0 *\n\
Wi 1001000 +6 0 *\n\
Fa 0 0.001 1 0 1001000 +5 0 *\n\
Fa 0 0.001 1 0 1001000 +5 0 *\n\
Sh 1001000 +4 0 +3 0 *\n\
Co 1001000 +2 0 *\n\
+1 0 *\n";
    let (facts, version) = crate::parse_text(text.as_bytes()).expect("parse text brep");
    let shape_payload = crate::ShapePayload::Text { version, facts };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let payload = crate::BrepPayloadRef {
        id: "test-payload",
        property: "test-property",
        payload: &shape_payload,
    };
    let mut profile = crate::tests::test_profile();
    profile.model_id = counting_model_id;
    PCURVE_ID_CALLS.with(|calls| calls.set(0));
    super::transfer(&ctx, &mut ir, payload, "test-object", &profile, &mut losses)
        .expect("transfer text brep");

    assert_eq!(PCURVE_ID_CALLS.with(Cell::get), 1);
    assert_eq!(ir.geometry.pcurves.len(), 1);
    assert_eq!(ir.geometry.coedges.len(), 2);
    assert!(ir.geometry.coedges.iter().all(|coedge| {
        coedge.pcurves.len() == 1 && coedge.pcurves[0].pcurve == ir.geometry.pcurves[0].id
    }));
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code.to_string() == "brep/pcurve.not-transferred")
            .count(),
        1
    );
}
