// SPDX-License-Identifier: Apache-2.0

use super::{attach, replaceable};
use crate::admission::FamilyEntityAdmission;
use crate::test_support::test_b2::b2_frame;
use crate::test_support::test_geometry::{circle_curve, line_pcurve, sphere_surface, xy_plane};
use crate::wire::records::consolidated_records;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
use cadmpeg_ir::geometry::{Curve, Surface};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Coedge, Edge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point, Sense, Vertex,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

const RADIUS: f64 = 2.5;
const EPSILON: f64 = 1.0e-12;
const ACTIVE: [f64; 2] = [2.4, 4.7];

fn compact(value: u8) -> u8 {
    value * 4 + 1
}
fn source() -> Vec<u8> {
    source_with_fit(0.0, 10)
}

fn source_without_map() -> Vec<u8> {
    let mut sphere = Vec::new();
    for value in [
        0.0,
        0.0,
        0.0,
        RADIUS,
        0.0,
        0.0,
        0.0,
        RADIUS,
        0.0,
        0.0,
        0.0,
        RADIUS,
        RADIUS,
        0.0,
        std::f64::consts::TAU,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
        RADIUS,
        0.0,
    ] {
        sphere.extend(value.to_le_bytes());
    }
    let mut jet = vec![compact(1), compact(5), compact(2), 0x0c];
    for parameter in [2.0_f64, 5.0] {
        jet.extend(parameter.to_le_bytes());
    }
    jet.extend([compact(2), 0]);
    for lane in [
        [0.2 * RADIUS, 0.8 * RADIUS],
        [0.0, 0.0],
        [0.2 * RADIUS, 0.2 * RADIUS],
        [0.0, 0.0],
    ] {
        for value in lane {
            jet.extend(value.to_le_bytes());
        }
    }
    jet.push(5);
    for value in [0.0_f64; 4].into_iter().chain(ACTIVE) {
        jet.extend(value.to_le_bytes());
    }
    jet.push(7);
    let mut jet_frame = vec![0xa5, 3, 0x20];
    jet_frame.extend(u32::try_from(jet.len()).expect("bounded jet").to_le_bytes());
    jet_frame.push(5);
    jet_frame.extend(jet);
    [
        b2_frame(0x2a, 5, &sphere),
        jet_frame,
        b2_frame(0x27, 5, &[]),
        b2_frame(0x18, 5, &[compact(1)]),
        b2_frame(0x5d, 5, &[]),
        b2_frame(0x5d, 5, &[]),
        b2_frame(0x5e, 5, &[compact(3), compact(2), compact(1), 3, 3, 0x21]),
        b2_frame(0x5f, 5, &[0x82, compact(7), 3, 5]),
        b2_frame(
            0x62,
            5,
            &[
                0x85,
                compact(7),
                compact(2),
                compact(7),
                compact(8),
                compact(8),
                1,
            ],
        ),
        b2_frame(0x5f, 5, &[0x82, compact(7), 3, 5]),
        b2_frame(
            0x62,
            5,
            &[
                0x85,
                compact(7),
                compact(4),
                compact(7),
                compact(10),
                compact(8),
                1,
            ],
        ),
    ]
    .concat()
}

fn fixture() -> CadIr {
    let mut ir = CadIr::empty();
    for (at, parameter) in ACTIVE.into_iter().enumerate() {
        let angle = 0.2 + 0.2 * (parameter - 2.0);
        let point = PointId::mint(format!("catia:test:point#{at}")).expect("point id");
        let vertex = VertexId::mint(format!("catia:test:vertex#{at}")).expect("vertex id");
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0))
                .expect("finite point"),
            Some(
                crate::assemble::cgm_source("vertex", 5 + u32::try_from(at).expect("port"))
                    .expect("source tag"),
            ),
        ));
        ir.geometry.vertices.push(Vertex::new(vertex, point));
    }
    let curve = CurveId::mint("catia:test:curve#edge").expect("curve id");
    ir.geometry.curves.push(Curve {
        source_object: Some(crate::assemble::cgm_source("edge-support", 7).expect("source tag")),
        ..Curve::new(
            curve.clone(),
            circle_curve(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            ),
        )
    });
    let edge = EdgeId::mint("catia:test:edge#one").expect("edge id");
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            ir.geometry.vertices[0].id.clone(),
            ir.geometry.vertices[1].id.clone(),
        )),
        ..Edge::new(
            edge.clone(),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([0.28, 0.74]))
                .expect("curve interval"),
        )
    });
    for side in 0..2 {
        let surface = SurfaceId::mint(format!("catia:test:surface#{side}")).expect("surface id");
        let face = FaceId::mint(format!("catia:test:face#{side}")).expect("face id");
        let owner_loop = LoopId::mint(format!("catia:test:loop#{side}")).expect("loop id");
        let coedge = CoedgeId::mint(format!("catia:test:coedge#{side}")).expect("coedge id");
        let geometry = if side == 0 {
            sphere_surface(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
        } else {
            xy_plane(Point3::new(0.0, 0.0, 0.0))
        };
        ir.geometry.surfaces.push(Surface {
            source_object: Some(
                crate::assemble::cgm_source("carrier", if side == 0 { 8 } else { 10 })
                    .expect("face tag"),
            ),
            ..Surface::new(surface.clone(), geometry)
        });
        ir.geometry.faces.push(Face::new(
            face.clone(),
            ShellId::mint("catia:test:shell#one").expect("shell id"),
            surface,
            Sense::Forward,
            FaceLoops::unspecified(vec![owner_loop.clone()]),
        ));
        ir.geometry.loops.push(Loop {
            id: owner_loop.clone(),
            face,
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![coedge.clone()], Vec::new()).expect("ring"),
            ),
        });
        ir.geometry.coedges.push(Coedge::new(
            coedge.clone(),
            owner_loop,
            edge.clone(),
            CoedgeId::mint(format!("catia:test:coedge#{}", 1 - side)).expect("radial id"),
            if side == 0 {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        ));
    }
    ir
}

fn add_existing(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    exactness: Exactness,
    tag: &str,
) {
    let id = PcurveId::mint("catia:test:pcurve#prior").expect("pcurve id");
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: line_pcurve(Point2::new(9.0, 8.0), Point2::new(1.0, 2.0)),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0]
        .pcurves
        .push(cadmpeg_ir::topology::PcurveUse::new(id.clone()));
    crate::assemble::annotate(
        annotations,
        &id,
        "MainDataStream+SurfacicReps",
        0,
        tag,
        exactness,
    )
    .expect("provenance");
    annotations
        .derived(&ir.geometry.coedges[0].id, "pcurves")
        .expect("generated use");
    annotations
        .field_exactness(&id, "geometry", exactness)
        .expect("geometry exactness");
}

fn attach_source(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    data: &[u8],
) -> super::AttachResult {
    crate::test_support::with_service_context(|ctx| {
        attach(
            ir,
            annotations,
            data,
            &consolidated_records(data),
            &mut crate::nurbs::LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(ctx),
        )
    })
    .expect("attach the source owner pcurves")
}

#[test]
fn source_closed_sphere_jet_keeps_its_native_interval_and_coedge_direction() {
    let data = source();
    let records = consolidated_records(&data);
    for (swap, sense) in [
        (false, Sense::Forward),
        (true, Sense::Forward),
        (false, Sense::Reversed),
    ] {
        let mut ir = fixture();
        if swap {
            let ends = ir.geometry.edges[0].ends.as_mut().expect("edge ends");
            std::mem::swap(&mut ends.start, &mut ends.end);
        }
        ir.geometry.coedges[0].sense = sense;
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        crate::test_support::with_service_context(|ctx| {
            let mut admission = FamilyEntityAdmission::new(ctx);
            assert_eq!(
                attach(
                    &mut ir,
                    &mut annotations,
                    &data,
                    &records,
                    &mut refusal,
                    &mut admission
                )
                .expect("source transfer")
                .pcurves,
                1
            );
            assert_eq!(admission.admitted(), 1);
        });
        let pcurve = &ir.geometry.pcurves[0];
        let range = pcurve
            .metadata
            .parameter_range()
            .expect("native range")
            .get();
        assert!(range
            .into_iter()
            .zip(ACTIVE)
            .all(|(a, b)| (a - b).abs() < EPSILON));
        let mut expected = ACTIVE;
        if swap ^ (sense == Sense::Reversed) {
            expected.reverse();
        }
        let use_range = ir.geometry.coedges[0].pcurves[0]
            .parameter_range
            .expect("directed source use")
            .endpoints();
        assert!(use_range
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < EPSILON));
        assert!(pcurve.metadata.fit_tolerance().is_none());
        assert_eq!(refusal.note_count(), 0);
    }
}

#[test]
fn source_jet_rebinds_generated_use_and_removes_its_orphaned_curve() {
    let data = source();
    let mut ir = fixture();
    let mut annotations = AnnotationBuilder::new();
    add_existing(
        &mut ir,
        &mut annotations,
        Exactness::Derived,
        "derived_surface_parameter_curve",
    );
    let prior = ir.geometry.pcurves[0].clone();
    assert_eq!(attach_source(&mut ir, &mut annotations, &data).pcurves, 1);
    assert_ne!(ir.geometry.coedges[0].pcurves[0].pcurve, prior.id);
    assert!(ir
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.id != prior.id));
    assert!(!annotations
        .annotations()
        .provenance
        .contains_key(prior.id.as_str()));
    assert!(!annotations
        .annotations()
        .exactness()
        .contains_key(prior.id.as_str()));
    let source_id = &ir.geometry.pcurves[0].id;
    assert!(!annotations
        .annotations()
        .provenance
        .contains_key(source_id.as_str()));
    assert_eq!(
        annotations.annotations().exactness()[source_id.as_str()].entity(),
        Exactness::Derived
    );
}

#[test]
fn native_unknown_pcurves_keep_all_model_and_annotation_values() {
    for (exactness, tag) in [
        (Exactness::ByteExact, "derived_surface_parameter_curve"),
        (Exactness::Unknown, "derived_surface_parameter_curve"),
    ] {
        let data = source();
        let mut ir = fixture();
        let mut annotations = AnnotationBuilder::new();
        add_existing(&mut ir, &mut annotations, exactness, tag);
        let before = ir.clone();
        let notes = annotations.annotations().clone();
        assert!(!replaceable(
            &ir.geometry.coedges[0],
            annotations.annotations()
        ));
        assert_eq!(attach_source(&mut ir, &mut annotations, &data).pcurves, 0);
        assert_eq!(ir, before);
        assert_eq!(annotations.annotations(), &notes);
    }
}

#[test]
fn resource_refusals_preserve_the_model() {
    let data = source();
    let records = consolidated_records(&data);
    for limit in [0_u64, 1] {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        if limit == 0 {
            policy.limits.max_entities = 0;
        } else {
            policy.limits.max_retained_bytes = 0;
        }
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&data, &arena, &policy)
            .expect("bounded source");
        let mut ir = fixture();
        let before = ir.clone();
        let mut annotations = AnnotationBuilder::new();
        let result = attach(
            &mut ir,
            &mut annotations,
            &data,
            &records,
            &mut crate::nurbs::LaneRefusals::new(),
            &mut FamilyEntityAdmission::new(&ctx),
        );
        assert!(matches!(
            result,
            Err(cadmpeg_core::CodecError::ResourceLimit(_))
        ));
        assert_eq!(ir, before);
        assert_eq!(annotations.build(), cadmpeg_ir::Annotations::default());
    }
}

#[test]
fn sphere_chart_scales_positions_and_both_derivative_channels_in_the_native_gauge() {
    use crate::wire::records::{ConsolidatedPcurve, ConsolidatedPcurveSite};
    let radius = 3.5;
    let stream = crate::test_support::test_b2::b2_sphere_stream_with_chart_radius(radius);
    let records = crate::wire::records::consolidated_records(&stream);
    let sphere = crate::families::b2::records::b2_spheres_from_records(&stream, &records)
        .next()
        .expect("sphere");
    let sites = [-2.0_f64, 1.0]
        .into_iter()
        .map(|t| ConsolidatedPcurveSite {
            knot: cadmpeg_ir::scalar::FiniteReal::new(t).expect("knot"),
            point: cadmpeg_ir::scalar::FiniteVector::new([
                radius * (0.2 + 0.3 * t + 0.05 * t * t),
                radius * (0.1 - 0.2 * t + 0.025 * t * t),
            ])
            .expect("point"),
            first_derivatives: cadmpeg_ir::scalar::FiniteVector::new([
                radius * (0.3 + 0.1 * t),
                radius * (-0.2 + 0.05 * t),
            ])
            .expect("first derivative"),
            second_derivatives: cadmpeg_ir::scalar::FiniteVector::new([
                radius * 0.1,
                radius * 0.05,
            ])
            .expect("second derivative"),
        })
        .collect::<Vec<_>>();
    let jet = ConsolidatedPcurve {
        pos: 0,
        support_id: 1,
        extrapolation_sites: 0,
        sites: sites.try_into().expect("ordered sites"),
        range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([-1.5, 0.75])
            .expect("active range"),
        tail: vec![7],
    };
    let geometry = super::super::consolidated_jet_pcurve(
        &jet,
        &super::super::ConsolidatedCarrierChart::Scaled(sphere.chart()),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("scaled jet");
    crate::test_support::with_service_context(|ctx| {
        for t in [-2.0_f64, -0.7, 0.4, 1.0] {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(ctx, &geometry, t)
                .expect("UV point")
                .get();
            assert!((uv.u - (0.2 + 0.3 * t + 0.05 * t * t)).abs() < EPSILON);
            assert!((uv.v - (0.1 - 0.2 * t + 0.025 * t * t)).abs() < EPSILON);
        }
    });
}

#[test]
fn another_model_arena_cannot_supply_the_generated_pcurve_identity() {
    let data = source();
    let mut admitted = fixture();
    assert_eq!(
        attach_source(&mut admitted, &mut AnnotationBuilder::new(), &data).pcurves,
        1
    );
    let id = admitted.geometry.pcurves[0].id.as_str();
    let mut ir = fixture();
    ir.geometry.points.push(Point::new(
        PointId::mint(id).expect("cross-arena identity"),
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("point"),
        None,
    ));
    let before = ir.clone();
    let mut annotations = AnnotationBuilder::new();
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 0);
    assert_eq!(result.unresolved_identity_collisions, 1);
    assert_eq!(result.unresolved_existing_uses, 0);
    assert_eq!(ir, before);
    assert_eq!(annotations.build(), cadmpeg_ir::Annotations::default());
}

fn source_with_fit(fit: f64, second_operand: u8) -> Vec<u8> {
    const SAMPLE_COUNT: u8 = 15;
    let mut data = source_without_map();
    let records = consolidated_records(&data);
    let payload = records[6].payload().expect("edge payload");
    data[payload.start] = 4 * 4 + 3;
    let mut map = vec![0x82, 0x08, 8, 0, 0x08, second_operand, 0, 0x0a];
    map.extend(0x1587_u16.to_le_bytes());
    for value in [0.0_f64, 1.0, 0.0, ACTIVE[0], ACTIVE[1]] {
        map.extend(value.to_le_bytes());
    }
    map.push(0x80 + SAMPLE_COUNT);
    for [lower, upper] in [[0.0_f64, 1.0], ACTIVE] {
        for at in 0..SAMPLE_COUNT {
            let value = lower + (upper - lower) * f64::from(at) / f64::from(SAMPLE_COUNT - 1);
            map.extend(value.to_le_bytes());
        }
    }
    map.extend(fit.to_le_bytes());
    data.extend([0xa5, 3, 0x25]);
    data.extend(u32::try_from(map.len()).expect("bounded map").to_le_bytes());
    data.push(5);
    data.extend(map);
    data
}

#[test]
fn a_generated_pcurve_shared_by_another_coedge_is_preserved() {
    let data = source();
    let mut ir = fixture();
    let mut annotations = AnnotationBuilder::new();
    add_existing(
        &mut ir,
        &mut annotations,
        Exactness::Derived,
        "derived_surface_parameter_curve",
    );
    let prior = ir.geometry.pcurves[0].clone();
    ir.geometry.coedges[1].pcurves = ir.geometry.coedges[0].pcurves.clone();
    let before = ir.clone();
    let prior_annotations = annotations.annotations().clone();
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 0);
    assert_eq!(result.unresolved_existing_uses, 1);
    assert_eq!(ir, before);
    assert_eq!(annotations.annotations(), &prior_annotations);
    assert_eq!(ir.geometry.pcurves, [prior]);
}

#[test]
fn source_endpoint_allowance_uses_the_exact_f32_rounding_cell() {
    const SOURCE_MODEL_FIT_MM: f64 = 1.0e-5;
    let stored = Point3::new(128.0, 0.0, 0.0);
    let cell_upper = f64::from(128.0_f32.next_up()).midpoint(128.0);
    assert!(super::endpoint_matches(
        Point3::new(cell_upper + SOURCE_MODEL_FIT_MM * 0.5, 0.0, 0.0),
        stored,
        SOURCE_MODEL_FIT_MM,
    ));
    assert!(!super::endpoint_matches(
        Point3::new(cell_upper + SOURCE_MODEL_FIT_MM * 2.0, 0.0, 0.0),
        stored,
        SOURCE_MODEL_FIT_MM,
    ));
}

#[test]
fn source_fit_tolerance_is_recorded_on_pcurve_metadata() {
    let data = source_with_fit(0.001, 10);
    let mut ir = fixture();
    let mut annotations = AnnotationBuilder::new();
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 1);
    assert_eq!(
        ir.geometry.pcurves[0]
            .metadata
            .fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.001)
    );
}

#[test]
fn analytic_cylinder_source_jet_is_transferred_or_reported() {
    let mut data = source_with_fit(0.0, 10);
    let mut cyl = Vec::new();
    for value in [0.0_f64, 0.0, 0.0] {
        cyl.extend(value.to_le_bytes());
    }
    cyl.push(0);
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, RADIUS, 0.0, 12.0, -3.0, 3.0,
    ] {
        cyl.extend(value.to_le_bytes());
    }
    cyl.push(7);
    let cyl_frame = b2_frame(0x28, 5, &cyl);
    let first_end = consolidated_records(&data)[0].range().expect("first").end;
    let rest = data.split_off(first_end);
    data = cyl_frame;
    data.extend(rest);

    let mut ir = fixture();
    ir.geometry.surfaces[0].geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .expect("cylinder"),
        ),
    );
    let mut annotations = AnnotationBuilder::new();
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert!(
        result.pcurves == 1 || result.unresolved_source_uses == 1,
        "cylinder jet was silently dropped: pcurves={}, unresolved={}",
        result.pcurves,
        result.unresolved_source_uses
    );
}

fn replace_first_carrier_frame(data: &mut Vec<u8>, class: u8, payload: &[u8]) {
    let first_end = consolidated_records(data)[0].range().expect("first").end;
    let rest = data.split_off(first_end);
    *data = b2_frame(class, 5, payload);
    data.extend(rest);
}

fn cylinder_payload() -> Vec<u8> {
    let mut cyl = Vec::new();
    for value in [0.0_f64, 0.0, 0.0] {
        cyl.extend(value.to_le_bytes());
    }
    cyl.push(0);
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, RADIUS, 0.0, 12.0, -3.0, 3.0,
    ] {
        cyl.extend(value.to_le_bytes());
    }
    cyl.push(7);
    cyl
}

#[test]
fn already_exact_coedge_is_skipped_without_loss() {
    let mut data = source_with_fit(0.0, 10);
    replace_first_carrier_frame(&mut data, 0x28, &cylinder_payload());
    let mut ir = fixture();
    let mut annotations = AnnotationBuilder::new();
    for (side, coedge) in ir.geometry.coedges.iter_mut().enumerate() {
        let id = PcurveId::mint(format!("catia:test:pcurve#exact{side}")).expect("pcurve id");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: line_pcurve(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)),
            metadata: PcurveMetadata::default(),
        });
        coedge
            .pcurves
            .push(cadmpeg_ir::topology::PcurveUse::new(id.clone()));
        crate::assemble::annotate(
            &mut annotations,
            &id,
            "MainDataStream+SurfacicReps",
            0,
            "exact_pcurve",
            Exactness::ByteExact,
        )
        .expect("provenance");
        annotations
            .field_exactness(&id, "geometry", Exactness::ByteExact)
            .expect("exact geometry");
        annotations
            .field_exactness(&coedge.id, "pcurves", Exactness::ByteExact)
            .expect("exact coedge pcurves");
    }

    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 0);
    assert_eq!(result.unresolved_source_uses, 0);
    assert_eq!(result.unresolved_existing_uses, 0);
    assert_eq!(result.unresolved_identity_collisions, 0);
}

#[test]
fn non_replaceable_cylinder_source_jet_is_reported() {
    let mut data = source_with_fit(0.0, 10);
    replace_first_carrier_frame(&mut data, 0x28, &cylinder_payload());
    let mut ir = fixture();
    ir.geometry.surfaces[0].geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .expect("cylinder"),
        ),
    );
    let mut annotations = AnnotationBuilder::new();
    add_existing(&mut ir, &mut annotations, Exactness::Derived, "kept");
    let prior_id = ir.geometry.pcurves[0].id.clone();
    annotations
        .annotate(
            prior_id,
            "catia:MainDataStream+SurfacicReps",
            Some(0),
            "kept",
            Exactness::Derived,
        )
        .expect("derived provenance makes coedge non-replaceable");
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 0);
    assert_eq!(result.unresolved_existing_uses, 1);
}

#[test]
fn plane_source_jet_is_reported_when_not_already_exact() {
    let mut data = source_with_fit(0.0, 10);
    let mut plane = Vec::new();
    for value in [0.0_f64, 0.0, 0.0] {
        plane.extend(value.to_le_bytes());
    }
    plane.push(0xc0);
    for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        plane.extend(value.to_le_bytes());
    }
    replace_first_carrier_frame(&mut data, 0x27, &plane);
    let mut ir = fixture();
    let mut annotations = AnnotationBuilder::new();
    let result = attach_source(&mut ir, &mut annotations, &data);
    assert_eq!(result.pcurves, 0);
    assert_eq!(result.unresolved_source_uses, 1);
}

#[test]
fn compatible_plane_source_jet_is_transferred() {
    let data = source_with_fit(0.0, 10);
    // Replace the class-0x20 jet with a straight line in the XY plane so its
    // lifted endpoints meet the fixture vertices on the XY plane.
    let mut jet = vec![compact(1), compact(5), compact(2), 0x0c];
    for parameter in [2.0_f64, 5.0] {
        jet.extend(parameter.to_le_bytes());
    }
    jet.extend([compact(2), 0]);
    for lane in [[0.0_f64, 3.0], [0.0, 0.0], [1.0, 1.0], [0.0, 0.0]] {
        for value in lane {
            jet.extend(value.to_le_bytes());
        }
    }
    jet.push(5);
    for value in [0.0_f64; 4].into_iter().chain(ACTIVE) {
        jet.extend(value.to_le_bytes());
    }
    jet.push(7);
    let mut jet_frame = vec![0xa5, 3, 0x20];
    jet_frame.extend(u32::try_from(jet.len()).expect("bounded jet").to_le_bytes());
    jet_frame.push(5);
    jet_frame.extend(jet);
    let records = consolidated_records(&data);
    let second_end = records[1].range().expect("second").end;
    let mut plane = Vec::new();
    for value in [0.0_f64, 0.0, 0.0] {
        plane.extend(value.to_le_bytes());
    }
    plane.push(0xc0);
    for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        plane.extend(value.to_le_bytes());
    }
    let mut rebuilt = b2_frame(0x27, 5, &plane);
    rebuilt.extend_from_slice(&jet_frame);
    rebuilt.extend_from_slice(&data[second_end..]);
    let mut ir = fixture();
    ir.geometry.surfaces[0].geometry = xy_plane(Point3::new(0.0, 0.0, 0.0));
    for (at, parameter) in ACTIVE.into_iter().enumerate() {
        let point_id = ir.geometry.points[at].id.clone();
        ir.geometry.points[at] = Point::new(
            point_id,
            FinitePoint3::new(Point3::new(parameter - 2.0, 0.0, 0.0)).expect("finite point"),
            Some(
                crate::assemble::cgm_source("vertex", 5 + u32::try_from(at).expect("port"))
                    .expect("source tag"),
            ),
        );
    }
    let mut annotations = AnnotationBuilder::new();
    let result = attach_source(&mut ir, &mut annotations, &rebuilt);
    assert_eq!(result.pcurves, 1);
    assert_eq!(result.unresolved_source_uses, 0);
}
