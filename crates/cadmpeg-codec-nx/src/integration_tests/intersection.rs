// SPDX-License-Identifier: Apache-2.0
//! Surface-intersection contracts that project into the NX IR or its report.

#![allow(clippy::unwrap_used)]

use crate::test_support::test_bytes::put_ref;
use crate::test_support::test_streams::{
    charted_intersection_curve_topology_partition_stream, ext11_charted_intersection_curve_stream,
    two_support_charted_intersection_curve_stream,
};
use cadmpeg_parasolid::xt::carrier::pcurves::test_support::pcurve_matches_edge;
use cadmpeg_parasolid::xt::carrier::pcurves::{
    complete_intersection_pcurves_from_coedge_incidence,
    complete_intersection_supports_from_edge_incidence,
};

use cadmpeg_ir::geometry::{
    pcurve::{PcurveGeometry, PcurveNurbs},
    procedural_curves::ProceduralCurveDefinition,
};
use cadmpeg_ir::math::Point2;

#[test]
fn intersection_support_completion_requires_one_unique_incident_complement() {
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        pcurve::Pcurve, ProceduralCurve,
    };
    use cadmpeg_ir::ids::{PcurveId, ProceduralCurveId};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let edge = ir.geometry.edges[0].clone();
    let incident = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == edge.id)
        .filter_map(|coedge| {
            let face = ir
                .geometry
                .loops
                .iter()
                .find(|loop_| loop_.id == coedge.owner_loop)?
                .face
                .clone();
            ir.geometry
                .faces
                .iter()
                .find(|candidate| candidate.id == face)
                .map(|face| face.surface.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(incident.len(), 2);
    let curve = edge.curve().cloned().expect("cube edge curve");
    let _attached = ir.geometry.add_procedural_curve(
        &curve,
        ProceduralCurve::new(
            ProceduralCurveId::mint("nx:test:intersection#0").expect("identity grammar"),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::try_new(
                    [
                        IntcurveSupportSide {
                            surface: Some(incident[0].clone()),
                            pcurve: None,
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                    [Vec::new(), Vec::new(), Vec::new()],
                )
                .unwrap(),
                asm: None,
                cache: None,
            },
        ),
    );

    complete_intersection_supports_from_edge_incidence(&mut ir);
    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("intersection");
    };
    assert_eq!(context.sides()[1].surface.as_ref(), Some(&incident[1]));

    let pcurve_id = PcurveId::mint("nx:test:pcurve#0").expect("identity grammar");
    let pcurve_geometry = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: pcurve_geometry.clone(),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::units::FiniteVector::new([0.0, 1.0]).expect("finite fixture range")),
            None,
        ),
    });
    let second_face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.surface == incident[1])
        .expect("second incident face")
        .id
        .clone();
    let second_loop = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.face == second_face)
        .expect("second incident loop")
        .id
        .clone();
    ir.geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.edge == edge.id && coedge.owner_loop == second_loop)
        .expect("second incident coedge")
        .pcurves = vec![cadmpeg_ir::topology::PcurveUse {
        pcurve: pcurve_id,
        isoparametric: None,
        parameter_range: None,
    }];

    complete_intersection_pcurves_from_coedge_incidence(&mut ir);
    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("intersection");
    };
    assert_eq!(
        context.sides()[1]
            .pcurve
            .as_ref()
            .map(|binding| &binding.geometry),
        Some(&pcurve_geometry)
    );
}

#[test]
fn intersection_rejection_report_counts_kept_constructions_by_cause() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .unwrap();
    put_ref(&mut stream, construction + 19, 998);
    let bytes = crate::test_support::test_prt::prt_with_partition(&stream);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                cadmpeg_core::decode::View::over_retained(&bytes),
            )
            .unwrap();
            let note = decoded
                .body
                .losses
                .iter()
                .find(|loss| loss.code.local_code() == "intersection.records-opaque")
                .unwrap();
            assert!(note.message.starts_with("1 surface-intersection record(s)"));
            assert!(note.message.ends_with(
                "Rejections: 1 missing support, 0 missing chart, 0 missing start term, \
                 0 missing end term, 0 endpoint mismatch."
            ));
        },
    );
}

#[test]
fn intersection_records_that_share_an_identity_are_each_given_up() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .unwrap();
    let payload = stream[construction + 2..construction + 31].to_vec();
    let declared = stream.len();
    stream.extend_from_slice(cadmpeg_parasolid::xt::layout_profile::TYPE_38_SCHEMA_HEADER);
    stream.extend_from_slice(&payload);
    let bytes = crate::test_support::test_prt::prt_with_partition(&stream);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                cadmpeg_core::decode::View::over_retained(&bytes),
            )
            .unwrap();
            let losses = &decoded.body.losses;
            assert!(losses
                .iter()
                .all(|loss| loss.code.local_code() != "intersection.records-opaque"));
            let parts = losses
                .iter()
                .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
                .filter(|loss| {
                    loss.message
                        .starts_with("part parasolid-record stream=\"nx:parasolid#0:")
                        && loss.message.contains("intersection.identity-duplicated")
                        && loss.message.contains("INTERSECTION 12")
                })
                .collect::<Vec<_>>();
            for offset in [construction, declared] {
                assert!(
                    parts.iter().any(|loss| loss
                        .message
                        .contains(&format!("\" offset={offset} length="))),
                    "the copy at {offset} is given up: {losses:#?}"
                );
            }
        },
    );
}

#[test]
fn unselected_parameter_complement_does_not_change_primary_chart() {
    let base = charted_intersection_curve_topology_partition_stream();
    let expected = cadmpeg_parasolid::xt::carrier::intersection::curves(
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
        &base,
        crate::parasolid::classify(&base).xt_kind(),
        cadmpeg_parasolid::xt::carrier::intersection::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert_eq!(expected.len(), 1);
    let delta = crate::test_support::test_streams::ext11_intersection_deltas(
        &ext11_charted_intersection_curve_stream(),
    );
    let file = crate::test_support::test_prt::prt_with_streams(&[&base, &delta]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let scan =
                crate::decode::scan(ctx, cadmpeg_core::decode::View::over_retained(&file)).unwrap();
            let sources = crate::native::substrate::topology_streams(&scan).unwrap();
            assert_eq!(sources[0], base.as_slice());
            assert!(sources[1].is_empty());
        },
    );
}

#[test]
fn intersection_pcurve_attachment_requires_face_incidence() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let edge =
            cadmpeg_ir::ids::EdgeId::mint("synthetic:cube:edge#0").expect("identity grammar");
        let surface = ir
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.edge == edge && coedge.id.as_str().contains("bottom"))
            .and_then(|coedge| {
                let loop_ = ir
                    .geometry
                    .loops
                    .iter()
                    .find(|loop_| loop_.id == coedge.owner_loop)?;
                ir.geometry
                    .faces
                    .iter()
                    .find(|face| face.id == loop_.face)
                    .map(|face| face.surface.clone())
            })
            .expect("bottom support surface");
        let pcurve = |end| PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), end],
                None,
                false,
            )
            .expect("valid intersection pcurve"),
        };

        assert!(pcurve_matches_edge(
            geometry_ctx,
            &ir,
            &edge,
            &surface,
            &pcurve(Point2::new(10.0, 0.0)),
            None,
        )
        .expect("evaluation stays within session limits"));
        assert!(!pcurve_matches_edge(
            geometry_ctx,
            &ir,
            &edge,
            &surface,
            &pcurve(Point2::new(10.0, 5.0)),
            None,
        )
        .expect("evaluation stays within session limits"));
    });
}

#[test]
fn an_intersection_record_that_names_no_surface_is_given_up() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .unwrap();
    put_ref(&mut stream, construction + 19, 1);
    put_ref(&mut stream, construction + 21, 1);
    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(
        &stream,
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
    );
    let node = graph
        .get(cadmpeg_parasolid::xt::node_kind::NodeKind::Intersection, 12)
        .expect("the record stays a framed INTERSECTION");
    assert_eq!(node.pos(), construction);
    let length = node.end() - node.pos();
    let bytes = crate::test_support::test_prt::prt_with_partition(&stream);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                cadmpeg_core::decode::View::over_retained(&bytes),
            )
            .unwrap();
            let losses = &decoded.body.losses;
            assert!(
                losses.iter().any(|loss| loss.code
                    == cadmpeg_ir::unknown::part::record_undecoded_kind()
                    && loss
                        .message
                        .starts_with("part parasolid-record stream=\"nx:parasolid#0:")
                    && loss
                        .message
                        .contains(&format!("\" offset={construction} length={length} record="))
                    && loss.message.contains("intersection.record-unresolved")
                    && loss.message.contains("INTERSECTION 12")),
                "{losses:#?}"
            );
        },
    );
}
