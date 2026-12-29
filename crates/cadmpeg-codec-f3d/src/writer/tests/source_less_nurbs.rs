// SPDX-License-Identifier: Apache-2.0
//! Writer-domain synthetic tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]
use cadmpeg_test_support::edit;

use cadmpeg_ir::geometry::CurveGeometry;

use std::io::{Cursor, Read};

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::native_fixture::{f3d_native, f3d_native_mut, TestEncode};
use crate::test_support::round_trip::{self, decode, into_source_less, write};
use crate::test_support::smbh_blends_fixture::synthetic_rb_blend_spl_sur_smbh;
use crate::test_support::smbh_geometry_fixture::{synthetic_geometry_smbh, synthetic_mixed_smbh};
use crate::test_support::smbh_pcurves_fixture::{
    synthetic_geometry_with_pcurve_smbh, synthetic_geometry_with_rational_pcurve_smbh,
};
use crate::test_support::smbh_surfaces_fixture::{
    expected_revision_surface_tail_discontinuities,
    expected_revision_surface_tail_parameterization, synthetic_cacheless_cyl_spl_sur_smbh,
    synthetic_versioned_cyl_spl_sur_smbh, synthetic_versioned_cyl_spl_sur_with_tail_smbh,
};
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

#[test]
fn generated_source_less_face_writes_rational_nurbs_surface_carrier() {
    use cadmpeg_ir::geometry::{nurbs::NurbsSurface, SolvedSurfaceGeometry, SurfaceGeometry};

    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let mut source_less = into_source_less(decode(source, "generated planar triangle decode"));
    let expected = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], true),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(0.0, 8.0, 1.0),
                    ],
                    vec![
                        cadmpeg_ir::math::Point3::new(12.0, 0.0, 2.0),
                        cadmpeg_ir::math::Point3::new(12.0, 8.0, 3.0),
                    ],
                ],
                Some(vec![1.0, 0.75, 1.25, 1.0])
                    .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
            ),
            false,
        )
        .expect("valid source-less rational surface"),
    );
    source_less.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(expected.clone());

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less rational NURBS surface encode",
        "source-less rational NURBS surface round trip",
    );
    assert_eq!(
        round_trip.ir().geometry.surfaces[0]
            .geometry
            .solved_cache()
            .expect("solved carrier"),
        &expected
    );
}

#[test]
fn generated_source_less_face_writes_rational_nurbs_edge_curve() {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;

    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let mut source_less = into_source_less(decode(source, "generated planar triangle decode"));
    let curve_id = CurveId::mint("generated:test:nurbs_curve#0").expect("identity grammar");
    let expected = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![-1.0, -1.0, -1.0, 2.0, 2.0, 2.0],
            vec![
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(5.0, 8.0, 1.0),
                cadmpeg_ir::math::Point3::new(10.0, 0.0, 2.0),
            ],
            Some(vec![1.0, 0.6, 1.0]),
            true,
        )
        .expect("valid source-less rational curve"),
    );
    source_less.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(expected.clone()),
    ));
    source_less.geometry.edges[0]
        .set_curve(Some(curve_id))
        .unwrap();
    source_less.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        source_less.geometry.edges[0].curve().cloned(),
        Some([-1.0, 2.0]),
    )
    .unwrap();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less rational NURBS curve encode",
        "source-less rational NURBS curve round trip",
    );
    assert_eq!(
        round_trip.ir().geometry.curves[0]
            .geometry
            .solved_cache()
            .expect("solved carrier"),
        &expected
    );
    assert_eq!(
        round_trip.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([-1.0, 2.0])
    );
}

#[test]
fn generated_source_less_face_writes_inline_nurbs_pcurve() {
    let source = f3d_with_smbh(&synthetic_geometry_with_pcurve_smbh());
    let source_less = into_source_less(decode(source, "generated inline pcurve decode"));
    let expected = source_less.geometry.pcurves[0].clone();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less inline pcurve encode",
        "source-less inline pcurve round trip",
    );
    assert_eq!(round_trip.ir().geometry.pcurves.len(), 1);
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].geometry,
        expected.geometry
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].wrapper_reversed(),
        expected.wrapper_reversed()
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].native_tail_flags(),
        expected.native_tail_flags()
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].uv_offset(),
        expected.uv_offset()
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].fit_tolerance(),
        expected.fit_tolerance()
    );
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .count(),
        1
    );
    let pcurve_coedge = round_trip
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| !coedge.pcurves.is_empty())
        .expect("generated coedge with pcurve");
    assert!(pcurve_coedge
        .pcurves
        .first()
        .is_some_and(|use_| use_.parameter_range.is_some()));
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, round_trip.ir())
            .expect("validate the native namespace")
    })
    .is_empty());
}

#[test]
fn generated_source_less_face_lowers_line_pcurve_exactly() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::math::Point2;

    let source = f3d_with_smbh(&synthetic_geometry_with_pcurve_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("generated inline pcurve decode");
    let mut source_less = into_source_less(decoded);
    let pcurve = &mut source_less.geometry.pcurves[0];
    pcurve.geometry = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(2.0, -1.0),
            Point2::new(0.5, 2.0),
        )
        .unwrap(),
    );
    let cadmpeg_ir::geometry::pcurve::PcurveMetadata::AsmInline { form: inline } =
        &mut pcurve.metadata
    else {
        panic!("decoded fixture uses ASM inline pcurve metadata")
    };
    {
        let replacement = [-2.0, 3.0];
        edit::replace(inline, |previous| {
            Ok::<_, &str>(cadmpeg_ir::geometry::pcurve::PcurveInlineForm::new(
                previous.wrapper_reversed,
                previous.native_tail_flags,
                cadmpeg_ir::scalar::FiniteVector::new(replacement).expect("finite fixture range"),
                previous.fit_tolerance(),
            ))
        })
    }
    .unwrap();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less line pcurve encode",
        "source-less line pcurve round trip",
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0]
            .uv_offset()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([-2.0, 3.0])
    );
    crate::test_support::smbh_pcurves_fixture::assert_pcurve_geometry_close(
        &round_trip.ir().geometry.pcurves[0].geometry,
        &PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(2.0, -1.0), Point2::new(2.5, 1.0)],
                None,
                false,
            )
            .unwrap(),
        },
    );
}

#[test]
fn generated_source_less_face_writes_rational_nurbs_pcurve() {
    let source = f3d_with_smbh(&synthetic_geometry_with_rational_pcurve_smbh());
    let source_less = into_source_less(decode(source, "generated rational pcurve decode"));
    let expected = source_less.geometry.pcurves[0].clone();
    assert!(matches!(
        &expected.geometry,
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs }
            if nurbs.pole_rows().weights() == Some(vec![1.0, 0.5])
    ));

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less rational pcurve encode",
        "source-less rational pcurve round trip",
    );
    assert_eq!(round_trip.ir().geometry.pcurves.len(), 1);
    let actual = &round_trip.ir().geometry.pcurves[0];
    assert_eq!(actual.geometry, expected.geometry);
    assert_eq!(actual.wrapper_reversed(), expected.wrapper_reversed());
    assert_eq!(actual.native_tail_flags(), expected.native_tail_flags());
    assert_eq!(actual.uv_offset(), expected.uv_offset());
    assert_eq!(actual.fit_tolerance(), expected.fit_tolerance());
}

#[test]
fn generated_source_less_face_preserves_multiple_loop_chain() {
    use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, PointId, VertexId};

    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let mut source_less = into_source_less(decode(source, "generated planar triangle decode"));

    let loop_id = LoopId::mint("generated:test:loop#1").expect("identity grammar");
    let mut coedge_ids = Vec::new();
    let coordinates = [[2.0, 2.0, 0.0], [4.0, 2.0, 0.0], [2.0, 4.0, 0.0]];
    for (index, [x, y, z]) in coordinates.into_iter().enumerate() {
        let point_id =
            PointId::mint(format!("generated:test:inner_point#{index}")).expect("identity grammar");
        source_less
            .geometry
            .points
            .push(cadmpeg_ir::topology::Point::new(
                point_id.clone(),
                cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z))
                    .expect("a finite position is a point"),
                None,
            ));
        let vertex_id = VertexId::mint(format!("generated:test:inner_vertex#{index}"))
            .expect("identity grammar");
        source_less
            .geometry
            .vertices
            .push(cadmpeg_ir::topology::Vertex::new(vertex_id, point_id));
    }
    let inner_vertices = source_less.geometry.vertices[3..]
        .iter()
        .map(|vertex| vertex.id.clone())
        .collect::<Vec<_>>();
    for index in 0..3 {
        let edge_id =
            EdgeId::mint(format!("generated:test:inner_edge#{index}")).expect("identity grammar");
        source_less.geometry.edges.push(cadmpeg_ir::topology::Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                inner_vertices[index].clone(),
                inner_vertices[(index + 1) % 3].clone(),
            )),
            ..cadmpeg_ir::topology::Edge::new(
                edge_id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(None, Some([0.0, 1.0])).unwrap(),
            )
        });
        let coedge_id = CoedgeId::mint(format!("generated:test:inner_coedge#{index}"))
            .expect("identity grammar");
        coedge_ids.push(coedge_id.clone());
        source_less
            .geometry
            .coedges
            .push(cadmpeg_ir::topology::Coedge::new(
                coedge_id.clone(),
                loop_id.clone(),
                edge_id,
                coedge_id,
                cadmpeg_ir::topology::Sense::Reversed,
            ));
    }

    let face_id = source_less.geometry.faces[0].id.clone();
    source_less.geometry.loops.push(cadmpeg_ir::topology::Loop {
        id: loop_id.clone(),
        face: face_id,
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new())
                .expect("fixture ring admission"),
        ),
    });
    let face_loops = source_less.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .chain(std::iter::once(loop_id))
        .collect();
    source_less.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(face_loops);

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less multiple-loop encode",
        "source-less multiple-loop round trip",
    );
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.loops.len(), 2);
    assert_eq!(round_trip.ir().geometry.faces[0].loops.stated().count(), 2);
    assert_eq!(round_trip.ir().geometry.coedges.len(), 6);
    assert_eq!(round_trip.ir().geometry.edges.len(), 6);
}

#[test]
fn generated_source_less_multi_face_writes_nurbs_carriers_and_pcurve() {
    use cadmpeg_ir::geometry::{
        nurbs::{NurbsCurve, NurbsSurface},
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, PcurveId};

    let source = f3d_with_smbh(&synthetic_mixed_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("generated shared-edge decode");
    let pcurve_source = f3d_with_smbh(&synthetic_geometry_with_pcurve_smbh());
    let pcurve = F3dCodec
        .decode(&mut Cursor::new(pcurve_source), &DecodeOptions::default())
        .expect("generated pcurve decode")
        .into_parts()
        .0
        .geometry
        .pcurves
        .into_iter()
        .next()
        .expect("generated pcurve");
    let mut source_less = into_source_less(decoded);

    let expected_surface = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], true),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(0.0, 10.0, 1.0),
                    ],
                    vec![
                        cadmpeg_ir::math::Point3::new(10.0, 0.0, 2.0),
                        cadmpeg_ir::math::Point3::new(10.0, 10.0, 3.0),
                    ],
                ],
                Some(vec![1.0, 0.8, 1.2, 1.0])
                    .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
            ),
            false,
        )
        .expect("valid shared rational surface"),
    );
    source_less.geometry.surfaces[1].geometry = SurfaceGeometry::Solved(expected_surface.clone());
    let curve_id = CurveId::mint("generated:test:shared_nurbs#0").expect("identity grammar");
    let expected_curve = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(5.0, 3.0, 1.0),
                cadmpeg_ir::math::Point3::new(10.0, 0.0, 0.0),
            ],
            Some(vec![1.0, 0.7, 1.0]),
            false,
        )
        .expect("valid shared rational curve"),
    );
    source_less.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(expected_curve.clone()),
    ));
    source_less.geometry.edges[0]
        .set_curve(Some(curve_id))
        .unwrap();
    let pcurve_id = PcurveId::mint("generated:test:pcurve#0").expect("identity grammar");
    let mut pcurve = pcurve;
    pcurve.id = pcurve_id.clone();
    let expected_pcurve = pcurve.geometry.clone();
    source_less.geometry.pcurves.push(pcurve);
    source_less.geometry.coedges[0].pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(pcurve_id)];

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less multi-face NURBS encode",
        "source-less multi-face NURBS round trip",
    );
    assert_eq!(
        round_trip.ir().geometry.surfaces[1]
            .geometry
            .solved_cache()
            .expect("solved carrier"),
        &expected_surface
    );
    assert_eq!(
        round_trip.ir().geometry.curves[0]
            .geometry
            .solved_cache()
            .expect("solved carrier"),
        &expected_curve
    );
    assert_eq!(
        round_trip.ir().geometry.pcurves[0].geometry,
        expected_pcurve
    );
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .count(),
        1
    );
}

#[test]
fn generated_source_less_unit_cube_writes_closed_shared_edge_shell() {
    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let tolerant_coedge = source_less.geometry.coedges[7].id.clone();
    f3d_native_mut(&mut source_less).tolerant_coedge_parameters =
        vec![cadmpeg_asm::brep::records::TolerantCoedgeParameters {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            coedge: tolerant_coedge,
            record_index: 0,
            parameter_range: cadmpeg_ir::scalar::FiniteVector::new([-1.5, 2.25])
                .expect("finite interval"),
            extension: cadmpeg_asm::brep::records::TolerantCoedgeExtension::None {},
        }];
    let encoded = write(&source_less, "source-less unit cube encode");
    {
        let mut archive = zip::ZipArchive::new(Cursor::new(&encoded)).unwrap();
        let mut stream = Vec::new();
        archive
            .by_name("FusionAssetName[Active]/Breps.BlobParts/BREP.generated.smbh")
            .unwrap()
            .read_to_end(&mut stream)
            .unwrap();
        let records = cadmpeg_asm::test_support::sab::frame(
            &stream,
            47,
            stream.len(),
            cadmpeg_asm::kernel_header::RefWidth::Eight,
        )
        .unwrap();
        let tolerant = records
            .iter()
            .find(|record| record.head() == "tcoedge")
            .expect("canonical tolerant coedge record");
        assert!(matches!(
            tolerant.chunk(13),
            Some(cadmpeg_asm::sab::Token::Ref(-1))
        ));
        assert!(matches!(
            tolerant.chunk(14),
            Some(cadmpeg_asm::sab::Token::Long(0))
        ));
        assert!(matches!(
            tolerant.chunk(15),
            Some(cadmpeg_asm::sab::Token::Long(0))
        ));
    }
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(round_trip.ir().geometry.bodies.len(), 1);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        source_less.geometry.bodies[0].name.as_deref()
    );
    assert_eq!(
        round_trip.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    assert_eq!(round_trip.ir().geometry.regions.len(), 1);
    assert_eq!(round_trip.ir().geometry.shells.len(), 1);
    assert_eq!(round_trip.ir().geometry.faces.len(), 6);
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .faces
            .iter()
            .map(|face| face.name.as_deref())
            .collect::<Vec<_>>(),
        source_less
            .geometry
            .faces
            .iter()
            .map(|face| face.name.as_deref())
            .collect::<Vec<_>>()
    );
    assert_eq!(round_trip.ir().geometry.loops.len(), 6);
    assert_eq!(round_trip.ir().geometry.coedges.len(), 24);
    assert_eq!(round_trip.ir().geometry.edges.len(), 12);
    assert_eq!(round_trip.ir().geometry.vertices.len(), 8);
    assert_eq!(round_trip.ir().geometry.points.len(), 8);
    assert_eq!(
        f3d_native(round_trip.ir()).tolerant_coedge_parameters[0]
            .parameter_range
            .get(),
        [-1.5, 2.25]
    );
    assert!(round_trip.ir().geometry.edges.iter().all(|edge| {
        round_trip
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == edge.id)
            .count()
            == 2
    }));
    let report = cadmpeg_check::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(report.is_ok(), "validation findings: {:?}", report.findings);
}

#[test]
fn generated_source_less_multi_face_writes_torus_and_circle_carriers() {
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::CurveId;

    let source = f3d_with_smbh(&synthetic_mixed_smbh());
    let mut source_less = into_source_less(decode(source, "generated shared-edge decode"));
    let expected_surface = SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            8.0,
            -3.0,
        )
        .unwrap(),
    );
    source_less.geometry.surfaces[1].geometry = SurfaceGeometry::Solved(expected_surface.clone());
    let curve_id = CurveId::mint("generated:test:shared_circle#0").expect("identity grammar");
    let expected_curve = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .unwrap(),
    );
    source_less.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(expected_curve.clone()),
    ));
    source_less.geometry.edges[0]
        .set_curve(Some(curve_id))
        .unwrap();
    source_less.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        source_less.geometry.edges[0].curve().cloned(),
        Some([0.25, 1.5]),
    )
    .unwrap();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less multi-face torus encode",
        "source-less multi-face torus round trip",
    );
    assert_eq!(
        round_trip.ir().geometry.surfaces[1].geometry,
        SurfaceGeometry::Solved(expected_surface)
    );
    assert_eq!(
        round_trip.ir().geometry.curves[0].geometry,
        CurveGeometry::Solved(expected_curve)
    );
    assert_eq!(
        round_trip.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.25, 1.5])
    );
}

#[test]
fn generated_source_less_multi_face_writes_cone_sphere_and_ellipse_carriers() {
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point3, Vector3};

    let source = f3d_with_smbh(&synthetic_mixed_smbh());
    let mut source_less = into_source_less(decode(source, "generated shared-edge decode"));
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            8.0,
            1.0,
            0.35,
        )
        .unwrap(),
    ));
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(-1.0, 4.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            -12.0,
        )
        .unwrap(),
    ));
    source_less.geometry.surfaces[0].geometry = cone.clone();
    source_less.geometry.surfaces[1].geometry = sphere.clone();
    let curve_id = CurveId::mint("generated:test:shared_ellipse#0").expect("identity grammar");
    let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            9.0,
            4.0,
        )
        .unwrap(),
    ));
    source_less
        .geometry
        .curves
        .push(Curve::new(curve_id.clone(), ellipse.clone()));
    source_less.geometry.edges[0]
        .set_curve(Some(curve_id))
        .unwrap();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less multi-face analytic encode",
        "source-less multi-face analytic round trip",
    );
    assert_eq!(round_trip.ir().geometry.surfaces[0].geometry, cone);
    assert_eq!(round_trip.ir().geometry.surfaces[1].geometry, sphere);
    assert_eq!(round_trip.ir().geometry.curves[0].geometry, ellipse);
}

#[test]
fn generated_source_less_writes_revision_gated_extrusion_definition() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_versioned_cyl_spl_sur_smbh())),
            &DecodeOptions::default(),
        )
        .expect("revision-gated extrusion decode");
    let mut source_less = into_source_less(decoded);
    let expected = source_less.geometry.procedural_surfaces[0].clone();
    let ProceduralSurfaceDefinition::Extrusion(definition_payload_0) = expected.definition() else {
        panic!("expected a revision-gated extrusion")
    };
    let Some(form) = definition_payload_0
        .revision_form()
        .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw)
    else {
        panic!("expected a revision-gated extrusion")
    };
    assert_eq!(form.revision.get(), 23100);
    assert_eq!(form.flags, [true]);
    assert!(form.cache.parameterization().is_none());
    assert_eq!(form.cache.parameterization(), None);
    assert_eq!(
        form.discontinuities,
        expected_revision_surface_tail_discontinuities()
    );
    assert!(!form.tail_flag);
    assert_eq!(
        expected
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.02)
    );

    let mut encoded = Vec::new();
    F3dCodec
        .encode(&source_less, &mut encoded)
        .expect("revision-gated extrusion encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("revision-gated extrusion round trip");
    let actual = &round_trip.ir().geometry.procedural_surfaces[0];
    assert_eq!(actual.definition(), expected.definition());
    assert_eq!(actual.cache_fit_tolerance(), expected.cache_fit_tolerance());

    source_less.geometry.procedural_surfaces[0].edit_definition(|definition| {
        let ProceduralSurfaceDefinition::Extrusion(definition_payload_0) = definition else {
            panic!("revision-gated extrusion")
        };
        let mut revision_form = definition_payload_0
            .revision_form()
            .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw);
        let Some(form) = &mut revision_form else {
            panic!("revision-gated extrusion")
        };
        form.flags = vec![false];
        *definition_payload_0 =
            cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                definition_payload_0.directrix().clone(),
                definition_payload_0
                    .parameter_interval()
                    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
                definition_payload_0.direction().get(),
                definition_payload_0
                    .native_position()
                    .map(cadmpeg_ir::scalar::FinitePoint3::get),
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
            )
            .unwrap();
    });
    let expected = source_less.geometry.procedural_surfaces[0].clone();
    let mut encoded = Vec::new();
    F3dCodec
        .encode(&source_less, &mut encoded)
        .expect("reversed-directrix extrusion encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("reversed-directrix extrusion round trip");
    assert_eq!(
        round_trip.ir().geometry.procedural_surfaces[0].definition(),
        expected.definition()
    );
}

#[test]
fn generated_source_less_writes_parameterized_extrusion_definition() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(
                &synthetic_versioned_cyl_spl_sur_with_tail_smbh(2),
            )),
            &DecodeOptions::default(),
        )
        .expect("parameterized extrusion decode");
    let source_less = into_source_less(decoded);
    let expected = source_less.geometry.procedural_surfaces[0].clone();
    assert_eq!(expected.cache_fit_tolerance(), None);

    let mut encoded = Vec::new();
    F3dCodec
        .encode(&source_less, &mut encoded)
        .expect("parameterized extrusion encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("parameterized extrusion round trip");
    let actual = &round_trip.ir().geometry.procedural_surfaces[0];
    assert_eq!(actual.cache_fit_tolerance(), None);
    let ProceduralSurfaceDefinition::Extrusion(definition_payload_0) = actual.definition() else {
        panic!("expected a parameterized revision-gated extrusion")
    };
    let Some(form) = definition_payload_0
        .revision_form()
        .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw)
    else {
        panic!("expected a parameterized revision-gated extrusion")
    };
    assert!(form.cache.parameterization().is_some());
    assert_eq!(
        form.cache.parameterization(),
        Some(&expected_revision_surface_tail_parameterization())
    );
    assert_eq!(actual.definition(), expected.definition());
}

#[test]
fn generated_cacheless_translational_extrusion_retains_exact_construction() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SurfaceGeometry};

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_cacheless_cyl_spl_sur_smbh())),
            &DecodeOptions::default(),
        )
        .expect("generated cache-less extrusion decode");

    assert_eq!(decoded.ir().geometry.procedural_surfaces.len(), 1);
    let procedural = &decoded.ir().geometry.procedural_surfaces[0];
    assert_eq!(procedural.cache_fit_tolerance(), None);
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) = procedural.definition() else {
        panic!("expected extrusion definition")
    };
    let directrix = definition_payload.directrix();
    let direction = definition_payload.direction();
    let parameter_interval = definition_payload.parameter_interval();
    let native_position = definition_payload.native_position();
    let None = definition_payload.revision_form() else {
        panic!("expected extrusion definition")
    };
    assert_eq!(
        parameter_interval.map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
        Some([0.25, 0.75])
    );
    assert_eq!(*direction, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 20.0));
    assert_eq!(
        native_position.map(cadmpeg_ir::scalar::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(40.0, 50.0, 60.0))
    );
    let directrix_geometry = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *directrix)
        .map(|curve| &curve.geometry);
    assert!(
        matches!(
            directrix_geometry,
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)))
        ),
        "unexpected extrusion directrix: {directrix_geometry:?}"
    );
    let u = 0.5;
    let v = 0.25;
    let directrix_point = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        directrix_geometry.expect("typed extrusion directrix"),
        u,
    )
    .expect("directrix evaluation");
    let surface_geometry = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            decoded
                .ir()
                .geometry
                .procedural_surface_owner(&procedural.id)
                == Some(&surface.id)
        })
        .map(|surface| &surface.geometry)
        .expect("extrusion surface carrier");
    let surface_point = cadmpeg_ir::eval::model_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::index::ModelIndex::new_model_only(decoded.ir()),
        surface_geometry,
        u,
        v,
    )
    .expect("procedural extrusion evaluation");
    assert_eq!(surface_point.x, directrix_point.x + v * direction.x);
    assert_eq!(surface_point.y, directrix_point.y + v * direction.y);
    assert_eq!(surface_point.z, directrix_point.z + v * direction.z);
    assert!(matches!(
        decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                decoded.ir().geometry.procedural_surface_owner(&procedural.id) == Some(&surface.id)
            })
            .map(|surface| &surface.geometry),
        Some(SurfaceGeometry::Procedural { construction, .. }) if *construction == procedural.id
    ));

    let expected_definition = procedural.definition().clone();
    let mut source_less = into_source_less(decoded);
    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less cache-less extrusion encode",
        "source-less cache-less extrusion round trip",
    );
    assert_eq!(round_trip.ir().geometry.procedural_surfaces.len(), 1);
    assert_eq!(
        round_trip.ir().geometry.procedural_surfaces[0].definition(),
        &expected_definition
    );
    assert_eq!(
        round_trip.ir().geometry.procedural_surfaces[0].cache_fit_tolerance(),
        None
    );
    assert!(matches!(
        round_trip
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                round_trip.ir().geometry.procedural_surface_owner(
                    &round_trip.ir().geometry.procedural_surfaces[0].id,
                ) == Some(&surface.id)
            })
            .map(|surface| &surface.geometry),
        Some(SurfaceGeometry::Procedural { construction, .. })
            if *construction == round_trip.ir().geometry.procedural_surfaces[0].id
    ));

    source_less.geometry.procedural_surfaces[0]
        .set_cache_fit_tolerance(Some(0.01))
        .unwrap();
    crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        &crate::loss::F3dLossCode::WriterBodyOmitted
            .kind()
            .to_string(),
        "cache-less F3D extrusion cannot carry a cache-fit tolerance",
    );
}

#[test]
fn generated_cacheless_circle_extrusion_decodes_as_analytic_cylinder() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_cacheless_cyl_spl_sur_smbh())),
            &DecodeOptions::default(),
        )
        .expect("generated cache-less extrusion decode");
    let mut source_less = into_source_less(decoded);
    let directrix = source_less.geometry.procedural_surfaces[0].edit_definition(|definition| {
        let ProceduralSurfaceDefinition::Extrusion(definition_payload) = definition else {
            panic!("expected extrusion definition")
        };
        let restored_cache = definition_payload.legacy_cache();
        *definition_payload =
            cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                definition_payload.directrix().clone(),
                Some([0.0, std::f64::consts::TAU]),
                Vector3::new(0.0, 0.0, -20.0),
                definition_payload
                    .native_position()
                    .map(cadmpeg_ir::scalar::FinitePoint3::get),
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                    definition_payload
                        .revision_form()
                        .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw),
                ),
            )
            .unwrap();
        let directrix = definition_payload.directrix().clone();
        definition
            .set_legacy_cache(restored_cache)
            .expect("the rebuilt construction states the same legacy cache slot");
        directrix
    });
    source_less
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == directrix)
        .expect("extrusion directrix")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(2.0, 3.0, 4.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .unwrap(),
    ));

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less circle extrusion encode",
        "source-less circle extrusion round trip",
    );
    let surface = round_trip
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            round_trip
                .ir()
                .geometry
                .procedural_surface_owner(&round_trip.ir().geometry.procedural_surfaces[0].id)
                == Some(&surface.id)
        })
        .expect("extrusion carrier");
    let SolvedSurfaceGeometry::Cylinder(cylinder_surface) = surface
        .geometry
        .solved_cache()
        .expect("extrusion solved cache")
    else {
        panic!("unexpected extrusion carrier: {:?}", surface.geometry)
    };
    let origin = cylinder_surface.origin();
    let axis = cylinder_surface.frame().axis().as_raw();
    let ref_direction = cylinder_surface.frame().reference().as_raw();
    let radius = cylinder_surface.radius().get();
    assert!((origin.x - 2.0).abs() < 1.0e-12);
    assert!((origin.y - 3.0).abs() < 1.0e-12);
    assert!((origin.z - 4.0).abs() < 1.0e-12);
    assert_eq!(*axis, Vector3::new(0.0, 0.0, -1.0));
    assert!((ref_direction.x - 1.0).abs() < 1.0e-12);
    assert!(ref_direction.y.abs() < 1.0e-12);
    assert!(ref_direction.z.abs() < 1.0e-12);
    assert!((radius - 5.0).abs() < 1.0e-12);
}

#[test]
fn generated_source_less_writes_rolling_ball_blend_definition() {
    let source = f3d_with_smbh(&synthetic_rb_blend_spl_sur_smbh());
    let mut source_less = into_source_less(decode(source, "generated rolling-ball decode"));
    let supports = match source_less.geometry.procedural_surfaces[0].definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
            definition_payload,
        ) => {
            let supports = definition_payload.supports();

            supports.each_ref().map(|support| {
                support
                    .as_ref()
                    .expect("rolling-ball support")
                    .surface
                    .clone()
            })
        }
        _ => panic!("expected rolling-ball definition"),
    };
    let spine = match source_less.geometry.procedural_surfaces[0].definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
            definition_payload,
        ) => {
            let spine = definition_payload.spine();

            spine.clone().expect("rolling-ball spine")
        }
        _ => panic!("unexpected branch"),
    };
    let support_geometries = [
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                cadmpeg_ir::math::Point3::new(10.0, -5.0, 2.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                7.5,
            )
            .unwrap(),
        )),
    ];
    for (support, geometry) in supports.iter().zip(&support_geometries) {
        source_less
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == *support)
            .expect("rolling-ball support carrier")
            .geometry = geometry.clone();
    }
    source_less
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == spine)
        .expect("rolling-ball spine carrier")
        .geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                cadmpeg_ir::math::Point3::new(-2.0, 4.0, 1.0),
                cadmpeg_ir::math::Point3::new(1.0, 3.0, 3.0),
            ],
            None,
            false,
        )
        .unwrap(),
    ));
    let expected = source_less.geometry.procedural_surfaces[0].clone();

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less rolling-ball encode",
        "source-less rolling-ball round trip",
    );
    assert_eq!(round_trip.ir().geometry.procedural_surfaces.len(), 1);
    let actual = &round_trip.ir().geometry.procedural_surfaces[0];
    assert_eq!(actual.definition(), expected.definition());
    assert_eq!(actual.cache_fit_tolerance(), expected.cache_fit_tolerance());
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
        definition_payload,
    ) = actual.definition()
    else {
        panic!("unexpected branch")
    };
    let supports = definition_payload.supports();
    let spine = definition_payload.spine();

    for (support, expected) in supports.iter().zip(support_geometries) {
        let support = support.as_ref().expect("round-trip rolling-ball support");
        let actual = round_trip
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == support.surface)
            .expect("round-trip rolling-ball support carrier");
        assert_eq!(actual.geometry, expected);
    }
    let spine = spine.as_ref().expect("round-trip rolling-ball spine");
    assert!(matches!(
        round_trip
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *spine)
            .map(|curve| &curve.geometry),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
            if curve.degree() == 1
                && curve.knots().as_slice() == [0.0, 0.0, 1.0, 1.0]
                && curve.control_points() == [
                    cadmpeg_ir::math::Point3::new(-2.0, 4.0, 1.0),
                    cadmpeg_ir::math::Point3::new(1.0, 3.0, 3.0),
                ]
    ));
}

fn subset_state(
    ir: &cadmpeg_ir::CadIr,
) -> (
    [f64; 2],
    cadmpeg_ir::geometry::nurbs::NurbsCurve,
    Vec<[f64; 2]>,
) {
    let (owner, interval) = ir
        .geometry
        .procedural_curves
        .iter()
        .find_map(|procedural| match procedural.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(subset) => {
                Some((
                    ir.geometry.procedural_curve_owner(&procedural.id)?,
                    subset.parameter_range().endpoints(),
                ))
            }
            _ => None,
        })
        .expect("subset construction");
    let curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *owner)
        .unwrap();
    let Some(SolvedCurveGeometry::Nurbs(cache)) = curve.geometry.solved() else {
        panic!("subset spline cache");
    };
    let ranges = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.curve() == Some(owner))
        .map(|edge| edge.param_range().unwrap().get())
        .collect();
    (interval, cache.clone(), ranges)
}

#[test]
fn generated_source_less_subset_curve_restates_its_stored_subset_int_cur() {
    use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_subset_curve_smbh;

    let source = f3d_with_smbh(&synthetic_geometry_with_subset_curve_smbh());
    let source_less = into_source_less(decode(source, "subset curve decode"));
    let (interval, cache, ranges) = subset_state(&source_less);
    assert_eq!(interval, [-1.5, 3.5]);
    let span = interval[1] - interval[0];
    assert!(!ranges.is_empty());
    for [start, end] in &ranges {
        assert!(
            *start >= 0.0 && *end <= span,
            "local edge range {start}..{end}"
        );
    }

    let round_trip = round_trip::write_and_decode(
        &source_less,
        "source-less subset curve encode",
        "source-less subset curve round trip",
    );
    let (round_interval, round_cache, round_ranges) = subset_state(round_trip.ir());
    assert_eq!(round_interval, interval);
    assert_eq!(round_cache.pole_rows(), cache.pole_rows());
    assert_eq!(round_cache.knots().len(), cache.knots().len());
    for (actual, expected) in round_cache.knots().iter().zip(cache.knots().iter()) {
        assert!(
            (actual - expected).abs() < 1.0e-12,
            "{actual} != {expected}"
        );
    }
    assert_eq!(round_ranges.len(), ranges.len());
    for (actual, expected) in round_ranges.iter().zip(&ranges) {
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1.0e-12,
                "{actual} != {expected}"
            );
        }
    }
}

/// A model whose first edge runs from x = 2 to x = 27 on the plane z = 0. The
/// first coedge runs in `sense` and its pcurve covers the edge over
/// `parameter_range`, with `knots` and `along`, the shares of the coedge at
/// which its poles lie.
fn planar_edge_with_pcurve(
    sense: cadmpeg_ir::topology::Sense,
    parameter_range: [f64; 2],
    knots: Vec<f64>,
    along: &[f64],
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::geometry::{Curve, SurfaceGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let source = f3d_with_smbh(&synthetic_geometry_with_pcurve_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("generated inline pcurve decode");
    let mut model = into_source_less(decoded);
    let geometry = &mut model.geometry;
    let coedge = &mut geometry.coedges[0];
    coedge.sense = sense;
    coedge.pcurves[0].parameter_range = Some(DirectedParameterRange::new(parameter_range).unwrap());
    let (edge, pcurve) = (coedge.edge.clone(), coedge.pcurves[0].pcurve.clone());
    let edge = geometry
        .edges
        .iter_mut()
        .find(|held| held.id == edge)
        .expect("owning edge");
    let curve = CurveId::mint("generated:test:edge-line#0").unwrap();
    edge.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve.clone()), Some([2.0, 27.0])).unwrap();
    geometry.curves.push(Curve::new(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    ));
    geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let points = along
        .iter()
        .map(|share| {
            let share = match sense {
                cadmpeg_ir::topology::Sense::Forward => *share,
                cadmpeg_ir::topology::Sense::Reversed => 1.0 - share,
            };
            Point2::new(2.0 + 25.0 * share, 0.0)
        })
        .collect::<Vec<_>>();
    let degree = u32::try_from(points.len() - 1).unwrap();
    geometry
        .pcurves
        .iter_mut()
        .find(|held| held.id == pcurve)
        .expect("pcurve record")
        .geometry = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            degree,
            knots,
            PcurveNurbsPoles::Polynomial { points },
            false,
        )
        .unwrap(),
    };
    model
}

#[test]
fn a_pcurve_with_its_own_parameter_is_written_over_the_parameter_of_its_edge() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::topology::Sense;

    for (sense, expected) in [
        (Sense::Forward, [0.2, 2.7]),
        (Sense::Reversed, [-2.7, -0.2]),
    ] {
        let model =
            planar_edge_with_pcurve(sense, [0.0, 1.0], vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        let written = round_trip::write_and_decode(&model, "encode", "round trip");
        let geometry = &written.ir().geometry;
        let [use_] = geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .collect::<Vec<_>>()[..]
        else {
            panic!("{sense:?}: the pcurve has one use");
        };
        let range = use_.parameter_range.expect("use range").endpoints();
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|held| held.id == use_.pcurve)
            .expect("pcurve record");
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            panic!("a written pcurve is a spline");
        };
        let knots = nurbs.knots().as_slice();
        assert_eq!(knots.len(), 4);
        for (actual, want) in knots
            .iter()
            .zip([expected[0], expected[0], expected[1], expected[1]])
            .chain(range.iter().zip(expected))
        {
            assert!(
                (actual - want).abs() <= 1.0e-12,
                "{sense:?}: {actual} is not {want}"
            );
        }
        let ends = match sense {
            Sense::Forward => [2.0, 27.0],
            Sense::Reversed => [27.0, 2.0],
        };
        for (actual, want) in nurbs.pole_rows().raw_points().iter().zip(ends) {
            assert!((actual.u - want).abs() <= 1.0e-12 && actual.v.abs() <= 1.0e-12);
        }
    }
}

#[test]
fn a_pcurve_with_another_rate_than_its_edge_is_written_at_the_parameter_of_its_edge() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;
    use cadmpeg_ir::topology::Sense;

    for sense in [Sense::Forward, Sense::Reversed] {
        let model = planar_edge_with_pcurve(
            sense,
            [0.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[0.0, 0.1, 1.0],
        );
        let written = round_trip::write_and_decode(&model, "encode", "round trip");
        let geometry = &written.ir().geometry;
        assert_eq!(geometry.pcurves.len(), model.geometry.pcurves.len());
        let use_ = geometry
            .coedges
            .iter()
            .find_map(|coedge| coedge.pcurves.first())
            .expect("the pcurve has one use");
        let [first, last] = use_.parameter_range.expect("use range").endpoints();
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|held| held.id == use_.pcurve)
            .expect("pcurve record");
        for share in [0.0, 0.1, 0.35, 0.5, 0.8, 1.0] {
            let at = first + share * (last - first);
            let uv = pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, at)
                .expect("pcurve point")
                .get();
            let along = match sense {
                Sense::Forward => share,
                Sense::Reversed => 1.0 - share,
            };
            assert!(
                (uv.u - (2.0 + 25.0 * along)).abs() <= 0.01 && uv.v.abs() <= 1.0e-9,
                "{sense:?} {share}: {uv:?}"
            );
        }
    }
}

#[test]
fn a_pcurve_that_leaves_its_edge_stays_only_within_its_own_fit_tolerance() {
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::{
        PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::Sense;

    let model = planar_edge_with_pcurve(
        Sense::Forward,
        [0.0, 1.0],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[0.0, 0.1, 1.0],
    );
    let bowed = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    Point2::new(2.0, 0.0),
                    Point2::new(4.5, 1.0),
                    Point2::new(27.0, 0.0),
                ],
            },
            false,
        )
        .unwrap(),
    };
    let used = model.geometry.coedges[0].pcurves[0].pcurve.clone();
    let written = model.geometry.pcurves.len();
    // The bow is 0.5 away from the edge at its middle.
    for (tolerance, kept) in [(None, false), (Some(0.2), false), (Some(0.6), true)] {
        let mut model = model.clone();
        let pcurve = model
            .geometry
            .pcurves
            .iter_mut()
            .find(|held| held.id == used)
            .expect("pcurve record");
        pcurve.geometry = bowed.clone();
        pcurve.metadata = PcurveMetadata::general(
            None,
            None,
            tolerance.map(|value| FitTolerance::try_new(value).unwrap()),
        );
        let (report, bytes) = round_trip::write_reported(&model, "encode");
        assert_eq!(
            report
                .losses
                .iter()
                .any(|loss| loss.code == crate::loss::F3dLossCode::WriterPcurveOmitted.kind()),
            !kept,
            "{tolerance:?}: {:#?}",
            report.losses
        );
        let decoded = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode");
        assert_eq!(
            decoded.ir().geometry.pcurves.len(),
            written - usize::from(!kept)
        );
    }
}

#[test]
fn a_pcurve_that_two_edges_cover_at_different_parameters_is_written_for_each() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::Curve;
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{EdgeCarrier, Sense};

    let mut model = planar_edge_with_pcurve(
        Sense::Forward,
        [0.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        &[0.0, 1.0],
    );
    let geometry = &mut model.geometry;
    let first = geometry.coedges[0].clone();
    let second = geometry
        .coedges
        .iter_mut()
        .find(|held| held.owner_loop == first.owner_loop && held.edge != first.edge)
        .expect("second coedge of the loop");
    second.sense = Sense::Forward;
    second.pcurves.clone_from(&first.pcurves);
    let edge = second.edge.clone();
    let (first, second) = (first.id, second.id.clone());
    // The same points at the parameters 12 to 37.
    let curve = CurveId::mint("generated:test:edge-line#1").unwrap();
    geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(-10.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    ));
    geometry
        .edges
        .iter_mut()
        .find(|held| held.id == edge)
        .expect("owning edge")
        .carrier = EdgeCarrier::new(Some(curve), Some([12.0, 37.0])).unwrap();
    let place = |id| model.geometry.coedges.iter().position(|held| held.id == id);
    let places = [first, second].map(|id| place(id).expect("coedge"));

    let (report, bytes) = round_trip::write_reported(&model, "encode");
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::F3dLossCode::WriterPcurveOmitted.kind()),
        "{:#?}",
        report.losses
    );
    let decoded = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    let used = places.map(|at| decoded.ir().geometry.coedges[at].pcurves[0].pcurve.clone());
    assert_ne!(used[0], used[1]);
}

#[test]
fn a_pcurve_that_meets_the_points_of_a_chord_edge_is_kept() {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::topology::Sense;

    let mut model = planar_edge_with_pcurve(
        Sense::Forward,
        [0.0, 1.0],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[0.0, 0.5, 1.0],
    );
    let geometry = &mut model.geometry;
    let coedge = &mut geometry.coedges[0];
    coedge.pcurves[0].parameter_range = None;
    let (edge, used) = (coedge.edge.clone(), coedge.pcurves[0].pcurve.clone());
    let edge = geometry
        .edges
        .iter_mut()
        .find(|held| held.id == edge)
        .expect("owning edge");
    let curve = edge.curve().expect("edge curve").clone();
    edge.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve.clone()), Some([0.0, 1.0])).unwrap();
    geometry
        .curves
        .iter_mut()
        .find(|held| held.id == curve)
        .expect("curve record")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(2.0, 0.0, 0.0),
                    Point3::new(14.5, 0.5, 0.0),
                    Point3::new(27.0, 0.0, 0.0),
                ],
            },
            false,
        )
        .unwrap(),
    ));
    geometry
        .pcurves
        .iter_mut()
        .find(|held| held.id == used)
        .expect("pcurve record")
        .geometry = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    Point2::new(2.0, 0.0),
                    Point2::new(14.5, 1.0),
                    Point2::new(27.0, 0.0),
                ],
            },
            false,
        )
        .unwrap(),
    };
    let expected = model.geometry.pcurves.len();
    let written = round_trip::write_and_decode(&model, "encode", "round trip");
    assert_eq!(written.ir().geometry.pcurves.len(), expected);
}

#[test]
fn sss_blend_spine_edit_patches_slice_curve_not_third_side() {
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_asm::nurbs::core::final_curve_patch_layout;
    use cadmpeg_asm::test_support::sab::frame;

    let smbh = crate::test_support::smbh_blends_fixture::synthetic_full_rolling_ball_smbh(
        "sss_blend_spl_sur",
    );
    let third_at = smbh
        .windows(5)
        .position(|w| w == b"third")
        .expect("third-side label in sss_blend_spl_sur fixture");
    let start = smbh
        .windows(11)
        .position(|w| w == b"\x0d\x09asmheader")
        .expect("asmheader in fixture");
    let end = smbh
        .windows(13)
        .position(|w| w == b"\x0d\x0bdelta_state")
        .expect("delta_state in fixture");
    let parsed = frame(&smbh, start, end, RefWidth::Eight).expect("parse SAB records");
    let spline = parsed
        .iter()
        .find(|record| record.head() == "spline")
        .expect("spline record");
    let layout = final_curve_patch_layout(spline.bytes_in(&smbh).expect("bytes"), RefWidth::Eight)
        .expect("final curve patch layout");
    let first_pole_at = spline.offset
        + layout
            .control_value_offsets()
            .next()
            .expect("first pole offset");
    assert!(
        first_pole_at < third_at,
        "spine curve layout (offset {first_pole_at}) points into the third side (after offset {third_at})"
    );
}

#[test]
fn generated_source_less_sphere_lune_round_trips_pole_edges_without_curves() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
    use cadmpeg_ir::geometry::pcurve::{
        Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
    };
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, EdgeId, FaceId, LoopId, PcurveId, RegionId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, PcurveUse, Region, Sense, Shell,
    };
    use cadmpeg_test_support::model::{id, push_edge, push_vertex};
    use std::f64::consts::{FRAC_PI_2, PI};

    let radius = 10.0;
    let sweep = FRAC_PI_2;
    let half = PI / 2.0;
    let z_axis = Vector3::new(0.0, 0.0, 1.0);
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        id(SurfaceId::mint, "surface", "face"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                z_axis,
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
    ));
    push_vertex(&mut ir, "south", Point3::new(0.0, 0.0, -radius));
    push_vertex(&mut ir, "north", Point3::new(0.0, 0.0, radius));
    for (name, angle) in [("start", 0.0_f64), ("end", sweep)] {
        let meridian = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(angle.cos(), angle.sin(), 0.0).cross(z_axis),
            Vector3::new(0.0, 0.0, -1.0),
            radius,
        )
        .unwrap();
        push_edge(
            &mut ir,
            name,
            SolvedCurveGeometry::Circle(meridian),
            [0.0, PI],
            ["south", "north"],
        );
    }
    for name in ["north", "south"] {
        let vertex = id(VertexId::mint, "vertex", name);
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
            ..Edge::new(id(EdgeId::mint, "edge", name), EdgeCarrier::unbounded(None))
        });
    }
    let mut make_pcurve = |name: &str, start: [f64; 2], end: [f64; 2], length: f64| {
        let pcurve = id(PcurveId::mint, "pcurve", name);
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    1,
                    vec![0.0, 0.0, length, length],
                    PcurveNurbsPoles::Polynomial {
                        points: vec![Point2::new(start[0], start[1]), Point2::new(end[0], end[1])],
                    },
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::general(None, None, None),
        });
        PcurveUse::new(pcurve)
    };
    let coedge_specs = [
        ("end", Sense::Forward, [sweep, -half], [sweep, half], PI),
        ("north", Sense::Forward, [sweep, half], [0.0, half], sweep),
        ("start", Sense::Reversed, [0.0, half], [0.0, -half], PI),
        (
            "south",
            Sense::Reversed,
            [sweep, -half],
            [0.0, -half],
            sweep,
        ),
    ];
    let loop_id = id(LoopId::mint, "loop", "face");
    let mut coedge_ids = Vec::with_capacity(4);
    for (name, sense, start, end, length) in coedge_specs {
        let coedge_id = id(CoedgeId::mint, "coedge", name);
        coedge_ids.push(coedge_id.clone());
        let pcurve = make_pcurve(name, start, end, length);
        ir.geometry.coedges.push(Coedge {
            pcurves: vec![pcurve],
            ..Coedge::new(
                coedge_id.clone(),
                loop_id.clone(),
                id(EdgeId::mint, "edge", name),
                coedge_id,
                sense,
            )
        });
    }
    let face_id = id(FaceId::mint, "face", "face");
    let shell_id = id(ShellId::mint, "shell", "sheet");
    let region_id = id(RegionId::mint, "region", "sheet");
    let body_id = id(BodyId::mint, "body", "sheet");
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(coedge_ids, Vec::new()).unwrap()),
    });
    ir.geometry.faces.push(Face::new(
        face_id,
        shell_id.clone(),
        id(SurfaceId::mint, "surface", "face"),
        Sense::Forward,
        FaceLoops::classified(loop_id, Vec::new()),
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body::new(body_id, BodyKind::Sheet));
    ir.finalize();

    let written = round_trip::write_and_decode(
        &ir,
        "source-less sphere lune with pole edges encode",
        "source-less sphere lune with pole edges round trip",
    );
    let geometry = &written.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.loops.len(), 1);
    assert_eq!(geometry.coedges.len(), 4);
    assert_eq!(geometry.edges.len(), 4);
    assert_eq!(geometry.vertices.len(), 2);
    let curve_of = |edge: &cadmpeg_ir::topology::Edge| {
        let curve_id = edge.curve().expect("edge carrier");
        geometry
            .curves
            .iter()
            .find(|curve| &curve.id == curve_id)
            .expect("curve record")
            .geometry
            .solved()
            .expect("solved curve")
    };
    let point_of = |vertex_id: &VertexId| {
        let vertex = geometry
            .vertices
            .iter()
            .find(|vertex| &vertex.id == vertex_id)
            .expect("vertex record");
        geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("point record")
            .position()
            .get()
    };
    let mut pole_z = Vec::new();
    let mut meridian_count = 0usize;
    for edge in &geometry.edges {
        let ends = edge.ends.as_ref().expect("edge endpoints");
        match curve_of(edge) {
            SolvedCurveGeometry::Degenerate(degenerate) => {
                assert_eq!(ends.start, ends.end);
                let at = point_of(&ends.start);
                assert!(at.distance(degenerate.point().get()) < 1.0e-9);
                pole_z.push(at.z);
            }
            SolvedCurveGeometry::Circle(_) => {
                assert_ne!(ends.start, ends.end);
                meridian_count += 1;
            }
            other => panic!("unexpected edge carrier after round trip: {other:?}"),
        }
    }
    pole_z.sort_by(f64::total_cmp);
    assert_eq!(pole_z.len(), 2);
    assert!((pole_z[0] + radius).abs() < 1.0e-9);
    assert!((pole_z[1] - radius).abs() < 1.0e-9);
    assert_eq!(meridian_count, 2);
}
