// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::default_trait_access)]

use crate::decode::pcurves::test_support::pcurve_matches_edge;
use crate::decode::pcurves::{
    complete_intersection_pcurves_from_coedge_incidence,
    complete_intersection_supports_from_edge_incidence,
};
use crate::test_support::test_bytes::put_f64;
use crate::test_support::test_bytes::put_ref;
use crate::test_support::test_bytes::put_vec3;
use crate::test_support::test_bytes::record;
use crate::test_support::test_streams::blend_bound_charted_intersection_curve_stream;
use crate::test_support::test_streams::charted_intersection_curve_topology_partition_stream;
use crate::test_support::test_streams::charted_intersection_with_edge_endpoint_witnesses_stream;
use crate::test_support::test_streams::ext11_charted_intersection_curve_stream;
use crate::test_support::test_streams::two_support_charted_intersection_curve_stream;

use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::math::Point2;
use std::collections::BTreeMap;

#[test]
fn intersection_support_completion_requires_one_unique_incident_complement() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::Pcurve;
    use cadmpeg_ir::geometry::ProceduralCurve;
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
fn intersection_construction_recovers_one_missing_term_from_unique_edge_endpoints() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 25, 1);
    let scan =
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    assert_eq!(scan.constructions.len(), 1);
    assert_eq!(scan.curves.len(), 1);
    assert_eq!(
        scan.rejected,
        crate::intersection::RejectionCounts::default()
    );
}

#[test]
fn intersection_construction_rejects_missing_term_without_topology_endpoint_match() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 25, 1);
    let chart = stream
        .windows(8)
        .position(|window| window == [0, 40, 0, 0, 0, 2, 0, 20])
        .expect("chart record");
    put_f64(&mut stream, chart + 60, 0.005);

    let scan =
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    assert_eq!(scan.constructions.len(), 1);
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_start_term, 1);
}

#[test]
fn intersection_auxiliaries_reject_duplicate_identities() {
    fn append_record(stream: &mut Vec<u8>, marker: &[u8], len: usize) {
        let start = stream
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("auxiliary record");
        let duplicate = stream[start..start + len].to_vec();
        stream.extend(duplicate);
    }

    let mut chart = charted_intersection_curve_topology_partition_stream();
    append_record(&mut chart, &[0, 40, 0, 0, 0, 2, 0, 20], 108);
    let scan =
        crate::intersection::scan(&chart, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_chart, 1);

    let base_term = charted_intersection_curve_topology_partition_stream();
    let mut term = base_term.clone();
    append_record(&mut term, &[0, 41, 0, 0, 0, 1, 0, 21], 34);
    assert_eq!(
        crate::test_support::with_decode_context(|_ctx| crate::intersection::term_use_records(
            &term,
            super::ChartPointLayout::Xyz3
        ))
        .len(),
        3
    );
    let scan = crate::test_support::with_decode_context(|_ctx| {
        crate::intersection::scan(&term, crate::intersection::ChartPointLayout::Xyz3)
    })
    .unwrap();
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_start_term, 1);

    let mut uv = charted_intersection_curve_topology_partition_stream();
    append_record(&mut uv, &[0, 204, 0, 0, 0, 4, 0, 23], 41);
    assert!(crate::intersection::support_uv_records(&uv).is_empty());
    let [curve] = crate::intersection::scan(&uv, crate::intersection::ChartPointLayout::Xyz3)
        .unwrap()
        .curves
        .try_into()
        .unwrap();
    assert_eq!(curve.support_uv, [None, None]);

    let mut blend_bound = blend_bound_charted_intersection_curve_stream();
    append_record(&mut blend_bound, &[0, 59, 0, 14], 24);
    assert!(crate::intersection::blend_bounds(&blend_bound).is_empty());
}

#[test]
fn blend_bound_in_the_first_support_slot_resolves_to_its_blend_surface() {
    let mut stream = blend_bound_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    let first = cadmpeg_core::decode::View::u16_be_at(&stream, intersection + 19).unwrap();
    put_ref(&mut stream, intersection + 19, 14);
    put_ref(&mut stream, intersection + 21, first);
    put_ref(&mut stream, intersection + 29, 1);

    let graph = crate::topology::Graph::parse(&stream);
    let scan = crate::intersection::scan_with_graph(
        &stream,
        &graph,
        crate::intersection::ChartPointLayout::Xyz3,
    )
    .unwrap();

    let [curve] = scan.curves.as_slice() else {
        panic!("the intersection has supports through the blend bound");
    };
    assert_eq!(u32::from(curve.primary_support), 13);
    assert_eq!(
        curve.secondary_support.map(u32::from),
        Some(u32::from(first))
    );
}

#[test]
fn intersection_rejection_census_requires_resolved_supports() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 19, 998);
    put_ref(&mut stream, intersection + 21, 999);
    put_ref(&mut stream, intersection + 23, 997);

    let scan =
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(
        scan.rejected,
        crate::intersection::RejectionCounts::default()
    );
}

#[test]
fn intersection_chart_rejects_unresolved_support_relation() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 19, 998);

    let scan =
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_support, 1);
    assert_eq!(scan.rejected.total(), 1);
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
    crate::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded =
                crate::decode::decode(ctx, cadmpeg_core::decode::View::over_retained(&bytes))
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
    stream.extend_from_slice(crate::topology::TYPE_38_SCHEMA_HEADER);
    stream.extend_from_slice(&payload);
    let bytes = crate::test_support::test_prt::prt_with_partition(&stream);
    crate::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded =
                crate::decode::decode(ctx, cadmpeg_core::decode::View::over_retained(&bytes))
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
fn declared_intersection_read_by_the_graph_at_its_offset_is_one_record() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .unwrap();
    let payload = stream[construction + 2..construction + 31].to_vec();
    let declared_at = stream.len();
    stream.extend_from_slice(crate::topology::TYPE_38_SCHEMA_HEADER);
    stream.extend_from_slice(&payload);
    let [declared] = crate::topology::declared_composite_curves(&stream)[..] else {
        panic!("one declared construction");
    };
    assert_eq!(declared.pos, declared_at);

    let mut framed = vec![declared];
    super::append_declared_composite_curves(&stream, &mut framed);
    assert_eq!(framed.len(), 1);

    let elsewhere = crate::topology::CompositeCurve {
        pos: construction,
        ..declared
    };
    let mut framed = vec![elsewhere];
    super::append_declared_composite_curves(&stream, &mut framed);
    assert_eq!(
        framed.iter().map(|curve| curve.pos).collect::<Vec<_>>(),
        [construction, declared_at]
    );

    let other = cadmpeg_parasolid::xmt::XmtTarget::from_wire(99);
    let mut header_references = declared.header_references;
    header_references[1] = other;
    let mut references = declared.references;
    references[5] = other;
    for contradictory in [
        crate::topology::CompositeCurve {
            xmt: declared.xmt + 1,
            ..declared
        },
        crate::topology::CompositeCurve {
            header_references,
            ..declared
        },
        crate::topology::CompositeCurve {
            sense: !declared.sense,
            ..declared
        },
        crate::topology::CompositeCurve {
            references,
            ..declared
        },
    ] {
        let mut framed = vec![contradictory];
        super::append_declared_composite_curves(&stream, &mut framed);
        assert_eq!(framed.len(), 2);
        assert!(framed.iter().all(|curve| curve.pos == declared_at));
    }
}

#[test]
fn intersection_rejects_duplicate_xmt_states_atomically() {
    let construction = |pos| crate::topology::CompositeCurve {
        xmt: 12,
        header_references: [None; 5],
        sense: true,
        references: [6, 7, 20, 21, 22, 23].map(cadmpeg_parasolid::xmt::XmtTarget::from_wire),
        pos,
        end: pos + 8,
    };
    let scan = crate::test_support::with_decode_context(|_ctx| {
        super::scan_with_auxiliaries(
            super::AuxiliaryMaps {
                charts: &BTreeMap::new(),
                terms: &BTreeMap::new(),
                uv: &BTreeMap::new(),
                bridges: &BTreeMap::new(),
            },
            &crate::topology::Graph::default(),
            vec![construction(10), construction(20)],
        )
    })
    .unwrap();

    assert!(scan.source_constructions.is_empty());
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(scan.duplicates.len(), 2);
    assert_eq!(scan.rejected.total(), 0);
}

#[test]
fn unanchored_delta_payload_does_not_replace_partition_intersection() {
    let base = charted_intersection_curve_topology_partition_stream();
    let scan =
        crate::intersection::scan(&base, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    let [construction] = scan.source_constructions.as_slice() else {
        panic!("one partition construction");
    };
    assert_eq!(construction.xmt, 12);
    assert_eq!(
        construction.pos,
        base.windows(4).position(|w| w == [0, 38, 0, 12]).unwrap()
    );
    assert_eq!(scan.curves.len(), 1);
    assert_eq!(
        scan.rejected,
        crate::intersection::RejectionCounts::default()
    );
}

#[test]
fn uncharted_intersection_requires_exact_topology_bounds() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    for offset in [23, 25, 27] {
        put_ref(&mut stream, intersection + offset, 1);
    }

    let scan =
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3).unwrap();
    let [uncharted] = scan.uncharted.as_slice() else {
        panic!("one bounded uncharted intersection");
    };
    assert!(uncharted
        .supports
        .references()
        .iter()
        .all(|support| u32::from(*support) > 1));
    assert_ne!(
        uncharted.supports.references()[0],
        uncharted.supports.references()[1]
    );
    assert!(uncharted.tolerance.get().is_finite() && uncharted.tolerance.get() > 0.0);

    let edge = stream
        .windows(4)
        .position(|window| window == [0, 16, 0, 8])
        .expect("edge record");
    stream[edge + 10..edge + 18].copy_from_slice(&f64::NAN.to_be_bytes());
    assert!(
        crate::intersection::scan(&stream, crate::intersection::ChartPointLayout::Xyz3)
            .unwrap()
            .uncharted
            .is_empty()
    );
}

#[test]
fn unselected_parameter_complement_does_not_change_primary_chart() {
    let base = charted_intersection_curve_topology_partition_stream();
    let expected = crate::intersection::scan(&base, super::ChartPointLayout::Xyz3).unwrap();
    assert_eq!(expected.curves.len(), 1);
    let delta = crate::test_support::test_streams::ext11_intersection_deltas(
        &ext11_charted_intersection_curve_stream(),
    );
    let file = crate::test_support::test_prt::prt_with_streams(&[&base, &delta]);
    crate::test_support::with_decode_context_over(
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
fn intersection_chart_accepts_encoded_count_without_arbitrary_ceiling() {
    let count = 1025usize;
    let mut chart = record(40, 60 + count * 24);
    chart[2..6]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_ref(&mut chart, 6, 20);
    put_f64(&mut chart, 8, 0.0);
    put_f64(&mut chart, 16, 1.0);
    chart[24..28]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_f64(&mut chart, 28, 0.00001);
    put_f64(&mut chart, 36, 0.001);
    put_f64(&mut chart, 44, -31_415_800_000_000.0);
    put_f64(&mut chart, 52, -31_415_800_000_000.0);
    for index in 0..count {
        put_vec3(
            &mut chart,
            60 + index * 24,
            [
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture integer is exactly representable")
                    * 0.001,
                0.0,
                0.0,
            ],
        );
    }

    let [chart] = {
        crate::intersection::chart_source_records(
            &chart,
            crate::intersection::ChartPointLayout::Xyz3,
        )
    }
    .try_into()
    .expect("one wide chart");
    assert_eq!(
        chart.data.count(),
        u32::try_from(count).expect("fixture value fits u32")
    );
    assert_eq!(chart.data.points().len(), count);
}

#[test]
fn intersection_chart_scan_does_not_admit_nested_counted_candidates() {
    let mut nested = record(40, 108);
    nested[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut nested, 6, 20);
    put_f64(&mut nested, 8, 0.0);
    put_f64(&mut nested, 16, 1.0);
    nested[24..28].copy_from_slice(&2u32.to_be_bytes());
    put_f64(&mut nested, 28, 0.000_01);
    put_f64(&mut nested, 36, 0.001);
    put_f64(&mut nested, 44, -31_415_800_000_000.0);
    put_f64(&mut nested, 52, -31_415_800_000_000.0);
    put_vec3(&mut nested, 60, [0.0, 0.0, 0.0]);
    put_vec3(&mut nested, 84, [0.01, 0.0, 0.0]);

    let count = 5;
    let mut outer = record(40, 60 + count * 24);
    outer[2..6]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_ref(&mut outer, 6, 21);
    put_f64(&mut outer, 8, 0.0);
    put_f64(&mut outer, 16, 1.0);
    outer[24..28]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_f64(&mut outer, 28, 0.000_01);
    put_f64(&mut outer, 36, 0.001);
    put_f64(&mut outer, 44, -31_415_800_000_000.0);
    put_f64(&mut outer, 52, -31_415_800_000_000.0);
    outer[60..60 + nested.len()].copy_from_slice(&nested);

    let records = {
        crate::intersection::chart_source_records(
            &outer,
            crate::intersection::ChartPointLayout::Xyz3,
        )
    };
    assert_eq!(records.len(), 1);
    assert_eq!(u32::from(records[0].xmt), 21);
    assert_eq!(records[0].data.points().len(), count);
}

#[test]
fn intersection_support_uv_scan_does_not_admit_nested_counted_candidates() {
    let mut nested = record(204, 25);
    nested[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut nested, 6, 24);
    nested[8] = 2;
    put_f64(&mut nested, 9, 0.0);
    put_f64(&mut nested, 17, 0.0);

    let mut outer = record(204, 41);
    outer[2..6].copy_from_slice(&4u32.to_be_bytes());
    put_ref(&mut outer, 6, 23);
    outer[8] = 2;
    outer[9..9 + nested.len()].copy_from_slice(&nested);

    let records = crate::intersection::support_uv_records(&outer);
    assert_eq!(records.len(), 1);
    assert_eq!(u32::from(records[0].xmt), 23);
    assert_eq!(records[0].values.values().len(), 4);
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
        ));
        assert!(!pcurve_matches_edge(
            geometry_ctx,
            &ir,
            &edge,
            &surface,
            &pcurve(Point2::new(10.0, 5.0)),
            None,
        ));
    });
}

#[test]
fn intersection_chart_rejects_nonfinite_millimeter_tolerance() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let chart = stream
        .windows(2)
        .position(|window| window == [0, 40])
        .expect("chart record");
    put_f64(&mut stream, chart + 28, f64::MAX);
    assert!(
        crate::intersection::curves(&stream, crate::intersection::ChartPointLayout::Xyz3)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn intersection_chart_parser_uses_only_the_explicit_row_layout() {
    let ext11 = ext11_charted_intersection_curve_stream();

    crate::test_support::with_decode_context(|_ctx| {
        let [chart] = crate::intersection::chart_source_records(
            &ext11,
            crate::intersection::ChartPointLayout::Xyz3,
        )
        .try_into()
        .expect("one physical xyz3 reading");
        assert_eq!(
            chart.data.point_layout(),
            crate::intersection::ChartPointLayout::Xyz3
        );
        assert_eq!(
            chart.data.points(),
            vec![cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 2]
        );
        assert_eq!(chart.data.native_parameters(), None);
        assert!(chart.data.into_samples(chart.preamble).is_none());
    });
    let [chart] = crate::test_support::with_decode_context(|_ctx| {
        crate::intersection::chart_source_records(
            &ext11,
            crate::intersection::ChartPointLayout::Ext11,
        )
    })
    .try_into()
    .expect("one ext11 chart");
    assert_eq!(
        chart.data.point_layout(),
        crate::intersection::ChartPointLayout::Ext11
    );
    assert_eq!(chart.data.native_parameters(), Some(vec![2.0, 5.0]));
}

#[test]
fn intersection_chart_accepts_finite_model_coordinates_without_magnitude_bound() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let chart = stream
        .windows(2)
        .position(|window| window == [0, 40])
        .expect("chart record");
    put_vec3(&mut stream, chart + 60, [1_000.0, 0.0, 0.0]);
    put_vec3(&mut stream, chart + 84, [1_000.01, 0.0, 0.0]);
    let [chart] = {
        crate::intersection::chart_source_records(
            &stream,
            crate::intersection::ChartPointLayout::Xyz3,
        )
    }
    .try_into()
    .expect("one large-coordinate chart");
    assert_eq!(chart.data.points()[0].x, 1_000_000.0);
    assert_eq!(chart.data.points()[1].x, 1_000_010.0);
}

#[test]
fn intersection_support_order_follows_values_marker_after_first_use_schema() {
    for declared in [false, true] {
        for (marker, duplicate, present, primary) in [
            (2, false, true, 6),
            (3, false, true, 13),
            (4, false, true, 6),
            (3, true, true, 6),
            (3, false, false, 6),
        ] {
            let mut stream = two_support_charted_intersection_curve_stream();
            let uv = stream
                .windows(8)
                .position(|window| window == [0, 204, 0, 0, 0, 8, 0, 23])
                .expect("support UV record");
            if marker != 4 {
                stream[uv + 2..uv + 6].copy_from_slice(&4u32.to_be_bytes());
                stream.drain(uv + 41..uv + 73);
                for (index, value) in [0.0, 0.0, 0.01, 0.0].into_iter().enumerate() {
                    put_f64(&mut stream, uv + 9 + index * 8, value);
                }
            }
            stream[uv + 8] = marker;
            if duplicate {
                let repeated = stream[uv..uv + 41].to_vec();
                stream.extend(repeated);
            }
            let construction = stream
                .windows(4)
                .position(|window| window == [0, 38, 0, 12])
                .expect("construction record");
            if !present {
                put_ref(&mut stream, construction + 29, 1);
            }
            if declared {
                stream.splice(
                    construction..construction + 2,
                    crate::topology::TYPE_38_SCHEMA_HEADER.iter().copied(),
                );
            }
            let scan = crate::test_support::with_decode_context(|_ctx| {
                super::scan(&stream, super::ChartPointLayout::Xyz3)
            })
            .unwrap();
            let [curve] = scan.curves.as_slice() else {
                panic!("one charted intersection: {declared}, {marker}, {duplicate}, {present}");
            };
            assert_eq!(u32::from(curve.primary_support), primary);
            assert_eq!(
                curve.secondary_support.map(u32::from),
                Some(if primary == 6 { 13 } else { 6 })
            );
            assert_eq!(scan.rejected, super::RejectionCounts::default());
            assert_eq!(curve.support_uv[0].is_some(), present && !duplicate);
            assert_eq!(
                curve.support_uv[1].is_some(),
                present && !duplicate && marker == 4
            );
        }
    }
}

#[test]
fn physical_chart_parser_retains_single_and_coincident_point_lanes() {
    for count in [1_usize, 2] {
        let mut bytes = record(40, 60 + count * 24);
        bytes[2..6].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_ref(&mut bytes, 6, 20);
        put_f64(&mut bytes, 8, 0.0);
        put_f64(&mut bytes, 16, 1.0);
        bytes[24..28].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_f64(&mut bytes, 28, 0.01);
        put_f64(&mut bytes, 36, 0.0);
        put_f64(&mut bytes, 44, super::MISSING_PARAMETER);
        put_f64(&mut bytes, 52, super::MISSING_PARAMETER);
        for point in 0..count {
            put_vec3(&mut bytes, 60 + point * 24, [1.0, 2.0, 3.0]);
        }
        let records = super::chart_source_records(&bytes, super::ChartPointLayout::Xyz3);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].data.count(), u32::try_from(count).unwrap());
        assert_eq!(
            records[0].data.points(),
            vec![cadmpeg_ir::math::Point3::new(1000.0, 2000.0, 3000.0); count]
        );
        assert!(super::chart_records(
            &bytes,
            super::ChartPointLayout::Xyz3,
            super::RecordStarts::Scan
        )
        .is_empty());
    }
}

#[test]
fn physical_support_uv_parser_retains_single_complete_tuples() {
    for marker in [2_u8, 3, 4] {
        let count = if marker == 4 { 4_usize } else { 2 };
        let mut bytes = record(204, 9 + count * 8);
        bytes[2..6].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_ref(&mut bytes, 6, 20);
        bytes[8] = marker;
        let records = super::support_uv_records(&bytes);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].values.count(), u32::try_from(count).unwrap());
        assert_eq!(records[0].values.marker(), marker);
    }
}

#[test]
fn auxiliary_source_parsers_reject_reserved_record_identities() {
    for identity in [0_u16, 1, 2] {
        let mut chart = record(40, 108);
        chart[2..6].copy_from_slice(&2_u32.to_be_bytes());
        put_ref(&mut chart, 6, identity);
        put_f64(&mut chart, 16, 1.0);
        chart[24..28].copy_from_slice(&2_u32.to_be_bytes());
        put_f64(&mut chart, 28, 0.01);
        put_f64(&mut chart, 44, super::MISSING_PARAMETER);
        put_f64(&mut chart, 52, super::MISSING_PARAMETER);
        put_vec3(&mut chart, 84, [1.0, 0.0, 0.0]);
        let mut term = record(41, 58);
        term[2..6].copy_from_slice(&2_u32.to_be_bytes());
        put_ref(&mut term, 6, identity);
        term[8..10].copy_from_slice(b"TF");
        let mut uv = record(204, 41);
        uv[2..6].copy_from_slice(&4_u32.to_be_bytes());
        put_ref(&mut uv, 6, identity);
        uv[8] = 2;
        crate::test_support::with_decode_context(|_ctx| {
            assert_eq!(
                super::chart_source_records(&chart, super::ChartPointLayout::Xyz3).len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::term_use_records(&term, super::ChartPointLayout::Xyz3).len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::support_uv_records(&uv).len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::term_at(
                    &term,
                    2,
                    super::TermUseFraming::DescriptorInline,
                    0,
                    super::ChartPointLayout::Xyz3,
                    true,
                )
                .is_some(),
                identity > 1
            );
            assert_eq!(
                super::uv_at(&uv, 2, super::SupportUvFraming::DescriptorInline, 0).is_some(),
                identity > 1
            );
        });
    }
}

#[test]
fn a_limit_without_term_use_reads_its_point_after_the_limit_type() {
    let mut bytes = vec![0, 41];
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(5u16.to_be_bytes());
    bytes.push(b'L');
    for value in [0.5f64, 0.0, 1.0] {
        bytes.extend(value.to_be_bytes());
    }
    crate::test_support::with_decode_context(|_ctx| {
        let (term, end) =
            super::term_use_at(&bytes, 0, super::ChartPointLayout::Xyz3, false).unwrap();
        assert_eq!(term.form, super::TermUseForm::L);
        assert_eq!(end, bytes.len());
        let point = term.data.point().get();
        assert_eq!((point[0], point[1], point[2]), (500.0, 0.0, 1000.0));
        let mut followed = bytes.clone();
        followed.extend([0, 29]);
        let tagged = super::term_use_at(&followed, 0, super::ChartPointLayout::Xyz3, true);
        assert!(tagged.is_none_or(|(term, _)| term.form != super::TermUseForm::L));
    });
}

#[test]
fn a_two_row_limit_without_term_use_reads_the_one_byte_t_form() {
    let mut bytes = vec![0, 41];
    bytes.extend(2u32.to_be_bytes());
    bytes.extend(7u16.to_be_bytes());
    bytes.push(b'T');
    for value in [0.25f64, -0.15, -0.06, 0.2, -0.1, -0.05] {
        bytes.extend(value.to_be_bytes());
    }
    crate::test_support::with_decode_context(|_ctx| {
        let (term, end) =
            super::term_use_at(&bytes, 0, super::ChartPointLayout::Xyz3, false).unwrap();
        assert_eq!(term.form, super::TermUseForm::T);
        assert_eq!(end, bytes.len());
        assert_eq!(term.data.point().get(), [250.0, -150.0, -60.0]);
    });
}

/// A base-13006 partition stream holding `nodes`, terminated.
fn partition(nodes: &[u8]) -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition) limits";
    let schema = b"SCH_999_13006";
    let mut bytes = b"PS".to_vec();
    for field in [&description[..], &schema[..]] {
        bytes.extend(u32::try_from(field.len()).unwrap().to_be_bytes());
        bytes.extend(field);
    }
    bytes.extend(0u32.to_be_bytes());
    bytes.extend(nodes);
    bytes.extend([0, 1, 0, 1]);
    bytes
}

/// A base-schema LIMIT: `type` and one Hvec row.
fn limit(xmt: u16, point: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0, 41];
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(xmt.to_be_bytes());
    bytes.push(b'L');
    for value in point {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

#[test]
fn a_terminated_stream_reads_limits_by_their_schema_at_node_starts() {
    let mut nodes = limit(5, [0.5, 0.0, 1.0]);
    nodes.extend(limit(6, [-0.5, 0.0, 1.0]));
    let stream = partition(&nodes);
    crate::test_support::with_decode_context(|_ctx| {
        let terms = super::stream_term_use_records(&stream, super::ChartPointLayout::Xyz3).unwrap();
        assert_eq!(terms.len(), 2);
        assert!(terms.iter().all(|term| term.form == super::TermUseForm::L));
        let points: Vec<_> = terms
            .iter()
            .map(|term| term.data.point().get()[0])
            .collect();
        assert_eq!(points, vec![500.0, -500.0]);
    });
}

#[test]
fn a_record_that_ends_before_its_node_end_is_not_read_at_that_node() {
    let mut bytes = limit(5, [0.5, 0.0, 1.0]);
    bytes.push(0);
    let node = 0..bytes.len();
    let starts = super::RecordStarts::Nodes {
        records: std::slice::from_ref(&node),
        limit_term_use: false,
    };
    crate::test_support::with_decode_context(|_ctx| {
        assert!(
            super::term_use_records_from(&bytes, super::ChartPointLayout::Xyz3, starts).is_empty()
        );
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
    let graph = crate::topology::Graph::parse(&stream);
    let node = graph
        .get(crate::framing::node_kind::NodeKind::Intersection, 12)
        .expect("the record stays a framed INTERSECTION");
    assert_eq!(node.pos(), construction);
    let length = node.end() - node.pos();
    let bytes = crate::test_support::test_prt::prt_with_partition(&stream);
    crate::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let decoded =
                crate::decode::decode(ctx, cadmpeg_core::decode::View::over_retained(&bytes))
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
