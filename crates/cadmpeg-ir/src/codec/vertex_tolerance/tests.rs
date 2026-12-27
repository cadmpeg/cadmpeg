// SPDX-License-Identifier: Apache-2.0

use super::{settle, widen};
use crate::annotations::{AnnotationBuilder, Annotations, StreamHandle};
use crate::codec::loss::DecodeLossCode;
use crate::codec::{DecodeBody, DecodeResult, Decoded};
use crate::examples::unit_cube;
use crate::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use crate::math::{Point3, Vector3};
use crate::provenance::Exactness;
use crate::source_fidelity::SourceFidelity;
use crate::test_support::vertex_tolerance::{
    assert_close, assert_widened_in_deltas, chained_corner_points, delta_vertex_tolerance,
    moved_corner_gap, moved_origin_corner, moved_point, vertex_id, vertex_tolerance,
};
use crate::topology::PcurveUse;
use crate::units::FinitePoint3;
use crate::CadIr;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::BTreeMap;

mod stored_history;

fn cube_with_corner_at(corner: usize, position: Point3) -> CadIr {
    let mut ir = unit_cube().unwrap();
    let suffix = format!("point#{corner}");
    ir.geometry
        .points
        .iter_mut()
        .find(|point| point.id.as_str().ends_with(&suffix))
        .unwrap()
        .set_position(FinitePoint3::new(position).unwrap());
    ir
}

#[test]
fn a_vertex_off_the_ends_of_its_edges_states_its_largest_distance_marked_derived() {
    let ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let decoded = Decoded {
        ir,
        body: DecodeBody::new(crate::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        )),
        source_fidelity: SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(
            b"test source",
        )),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let result = DecodeResult::from_decoded(
        &ctx,
        decoded,
        crate::format_id!("test"),
        &crate::report::strictness::Strictness::default(),
    )
    .unwrap();
    ctx.finish_session().unwrap();

    let expected = 0.02 * 3.0_f64.sqrt();
    let stated = vertex_tolerance(&result.ir().geometry, 0).unwrap();
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
    for corner in 1..8 {
        assert_eq!(vertex_tolerance(&result.ir().geometry, corner), None);
    }
    let vertex = result
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with("vertex#0"))
        .unwrap();
    let note = &result.source_fidelity().annotations.exactness()[vertex.id.as_str()];
    assert_eq!(note.entity(), Exactness::ByteExact);
    assert_eq!(
        note.fields()
            .iter()
            .map(|(field, exactness)| (field.as_str(), *exactness))
            .collect::<Vec<_>>(),
        [("tolerance", Exactness::Derived)]
    );
    let widened = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == DecodeLossCode::VertexToleranceWidened.note("").code)
        .collect::<Vec<_>>();
    let [loss] = widened.as_slice() else {
        panic!("one loss for the widened vertex: {widened:?}");
    };
    assert_eq!(loss.severity, crate::report::Severity::Info);
    assert!(
        loss.message.starts_with("widened 1 vertex tolerance(s)")
            && loss.message.ends_with(&format!(": {}", vertex.id.as_str())),
        "{}",
        loss.message
    );
}

#[test]
fn a_vertex_on_a_carrier_far_from_its_end_keeps_its_tolerance() {
    let mut ir = cube_with_corner_at(1, Point3::new(5.0, 0.0, 0.0));
    let before = ir.clone();
    let mut annotations = Annotations::default();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

#[test]
fn a_vertex_whose_point_the_decoder_computed_keeps_its_tolerance() {
    let mut ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let point = ir
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str().ends_with("point#0"))
        .unwrap()
        .id
        .clone();
    let mut builder = AnnotationBuilder::new();
    builder.exactness(&point, Exactness::Derived);
    let mut annotations = builder.build();
    let before = ir.clone();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

fn cube_with_derived_fields(curve_field: &str, edge_field: &str) -> (CadIr, Annotations) {
    let ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let mut builder = AnnotationBuilder::new();
    for curve in &ir.geometry.curves {
        builder.derived(&curve.id, curve_field).unwrap();
    }
    for edge in &ir.geometry.edges {
        builder.derived(&edge.id, edge_field).unwrap();
    }
    (ir, builder.build())
}

#[test]
fn a_converted_line_direction_and_edge_range_leave_their_records_measured() {
    let (mut ir, mut annotations) =
        cube_with_derived_fields("geometry.value.direction", "carrier.param_range");
    let [widened] = &widen(&mut ir, &mut annotations, &DecodePolicy::default())[..] else {
        panic!("one loss");
    };
    assert!(
        widened.message.starts_with("widened 1 vertex tolerance(s)"),
        "{}",
        widened.message
    );
    let expected = 0.02 * 3.0_f64.sqrt();
    let stated = vertex_tolerance(&ir.geometry, 0).unwrap();
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
}

#[test]
fn a_curve_whose_geometry_the_decoder_computed_keeps_its_vertices_tolerances() {
    for curve_field in ["geometry", "geometry.value.origin"] {
        let (mut ir, mut annotations) =
            cube_with_derived_fields(curve_field, "carrier.param_range");
        let before = ir.clone();
        assert_eq!(
            widen(&mut ir, &mut annotations, &DecodePolicy::default()),
            [],
            "{curve_field}"
        );
        assert_eq!(ir, before, "{curve_field}");
    }
}

fn cube_with_face_pcurves(position: Point3, axis: Vector3) -> (CadIr, Annotations) {
    let stored = unit_cube().unwrap();
    let mut ir = cube_with_corner_at(0, position);
    let corner = |vertex: &crate::ids::VertexId| {
        let vertex = stored
            .geometry
            .vertices
            .iter()
            .find(|candidate| &candidate.id == vertex)
            .unwrap();
        stored
            .geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let on_plane = |coedge: &crate::topology::Coedge| {
        let edge = stored
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        edge.vertices().all(|vertex| {
            let at = corner(vertex);
            at.x * axis.x + at.y * axis.y + at.z * axis.z == 0.0
        })
    };
    let face = stored
        .geometry
        .faces
        .iter()
        .find(|face| {
            stored
                .geometry
                .loops
                .iter()
                .filter(|lp| lp.face == face.id)
                .all(|lp| {
                    stored
                        .geometry
                        .coedges
                        .iter()
                        .filter(|coedge| coedge.owner_loop == lp.id)
                        .all(on_plane)
                })
        })
        .unwrap();
    let plane = stored
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap()
        .geometry
        .solved()
        .unwrap()
        .clone();
    let loops: Vec<_> = stored
        .geometry
        .loops
        .iter()
        .filter(|lp| lp.face == face.id)
        .map(|lp| lp.id.clone())
        .collect();
    for coedge in &mut ir.geometry.coedges {
        if !loops.contains(&coedge.owner_loop) {
            continue;
        }
        let edge = stored
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        let ends = edge.ends.as_ref().unwrap();
        let uv = |vertex| {
            crate::eval::analytic_surface_parameters_solved(&plane, corner(vertex))
                .unwrap()
                .get()
        };
        let pcurve: crate::ids::PcurveId =
            format!("test:model:pcurve#{}", ir.geometry.pcurves.len())
                .try_into()
                .unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    PcurveNurbsPoles::Polynomial {
                        points: vec![uv(&ends.start), uv(&ends.end)],
                    },
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });
        coedge.pcurves.push(PcurveUse {
            pcurve,
            isoparametric: None,
            parameter_range: None,
        });
    }
    let mut builder = AnnotationBuilder::new();
    for curve in &ir.geometry.curves {
        builder.exactness(&curve.id, Exactness::Derived);
    }
    (ir, builder.build())
}

#[test]
fn a_vertex_off_its_face_surface_states_its_distance_from_the_pcurve_images() {
    let (mut ir, mut annotations) =
        cube_with_face_pcurves(Point3::new(0.0, 0.0, -0.03), Vector3::new(0.0, 0.0, 1.0));
    let [widened] = &widen(&mut ir, &mut annotations, &DecodePolicy::default())[..] else {
        panic!("one loss");
    };
    assert!(
        widened.message.starts_with("widened 1 vertex tolerance(s)"),
        "{}",
        widened.message
    );
    let stated = vertex_tolerance(&ir.geometry, 0).unwrap();
    assert!(
        (stated - 0.03).abs() <= 16.0 * f64::EPSILON * 0.03,
        "{stated}"
    );
}

#[test]
fn a_vertex_on_its_face_surface_keeps_its_tolerance_against_the_pcurve_images() {
    let (mut ir, mut annotations) =
        cube_with_face_pcurves(Point3::new(0.0, 0.0, -0.03), Vector3::new(1.0, 0.0, 0.0));
    let before = ir.clone();
    assert_eq!(
        widen(&mut ir, &mut annotations, &DecodePolicy::default()),
        []
    );
    assert_eq!(ir, before);
}

#[test]
fn a_session_refusal_widens_nothing_and_is_charged() {
    let mut ir = cube_with_corner_at(0, Point3::new(-0.02, -0.02, -0.02));
    let before = ir.clone();
    let mut annotations = Annotations::default();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 0;
    let [loss] = &widen(&mut ir, &mut annotations, &policy)[..] else {
        panic!("one loss");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceUnmeasured.note("").code
    );
    assert_eq!(loss.severity, crate::report::Severity::Warning);
    assert_eq!(ir, before);
    assert_eq!(annotations, Annotations::default());
}

fn moved_edge_line(ir: &CadIr, offset: f64) -> crate::geometry::Curve {
    let mut line = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str().ends_with("curve#0"))
        .unwrap()
        .clone();
    line.geometry =
        crate::geometry::CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, -offset),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
    line
}

#[test]
fn a_base_vertex_copied_into_a_delta_is_annotated_as_the_base_record_with_a_derived_tolerance() {
    let mut ir = crate::test_support::design::document();
    let first = ir.design.evaluations[0].id.clone();
    let line = moved_edge_line(&ir, 0.05);
    ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .curves = vec![line];
    let mut chained = ir.design.evaluations[0].clone();
    chained.id = crate::test_support::design::id("evaluation", "a-chained");
    let content = chained.content.as_mut().unwrap();
    content.base = crate::design::evaluation::StateBase::Evaluation(first.clone());
    content.delta.records.curves = vec![moved_edge_line(&ir, 0.08)];
    let second = chained.id.clone();
    ir.design.evaluations.insert(0, chained);
    let vertex = vertex_id(&ir, 0);
    let stream = StreamHandle::new(crate::stream_name!("source"));
    let mut builder = AnnotationBuilder::new();
    builder.note(&vertex, &stream, 11, None);
    let mut annotations = builder.build();
    let read = annotations.provenance[vertex.as_str()].clone();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    assert_eq!(losses.len(), 1, "{losses:?}");
    for holder in [first.as_str(), second.as_str()] {
        let key = format!("{holder} {vertex}");
        assert_eq!(annotations.provenance[key.as_str()], read);
        let note = &annotations.exactness()[key.as_str()];
        assert_eq!(note.entity(), Exactness::ByteExact);
        assert_eq!(
            note.fields()
                .iter()
                .map(|(field, exactness)| (field.as_str(), *exactness))
                .collect::<Vec<_>>(),
            [("tolerance", Exactness::Derived)]
        );
    }
    let other = format!("{first} {}", vertex_id(&ir, 1));
    assert!(!annotations.provenance.contains_key(other.as_str()));
    let [chained, base] = &ir.design.evaluations[..2] else {
        panic!("unexpected branch")
    };
    assert_close(
        delta_vertex_tolerance(&chained.content.as_ref().unwrap().delta, 0),
        0.08,
    );
    assert_close(
        delta_vertex_tolerance(&base.content.as_ref().unwrap().delta, 0),
        0.05,
    );
}

#[test]
fn a_ceiling_met_in_the_resolved_states_keeps_the_current_widening_and_is_charged() {
    let mut ir = crate::test_support::design::document();
    let corner = moved_origin_corner(&ir);
    for point in &mut ir.geometry.points {
        if point.id == corner.id {
            *point = corner.clone();
        }
    }
    let line = moved_edge_line(&ir, 0.05);
    ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .curves = vec![line];
    let before = ir.design.clone();
    let mut annotations = Annotations::default();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 1;
    let losses = widen(&mut ir, &mut annotations, &policy);
    let [widened, unmeasured] = &losses[..] else {
        panic!("two losses: {losses:?}");
    };
    assert_eq!(
        widened.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    assert!(
        widened
            .message
            .ends_with(&format!(": {}", vertex_id(&ir, 0))),
        "{}",
        widened.message
    );
    assert_eq!(
        unmeasured.code,
        DecodeLossCode::VertexToleranceUnmeasured.note("").code
    );
    assert!(
        unmeasured
            .message
            .ends_with(&format!(": {}", ir.design.evaluations[0].id.as_str())),
        "{}",
        unmeasured.message
    );
    assert_close(
        vertex_tolerance(&ir.geometry, 0).unwrap(),
        moved_corner_gap(),
    );
    assert_eq!(ir.design, before);
}

#[test]
fn a_state_measured_after_its_base_restates_no_vertex_its_base_widens() {
    let mut ir = crate::test_support::design::document();
    let corner = moved_origin_corner(&ir);
    let far = ir
        .geometry
        .points
        .iter()
        .find(|point| point.position().get() == Point3::new(10.0, 10.0, 10.0))
        .unwrap()
        .clone();
    let base = &mut ir.design.evaluations[0];
    base.content.as_mut().unwrap().delta.records.points = vec![corner];
    let holder = base.id.as_str().to_owned();
    let mut chained = base.clone();
    chained.id = crate::test_support::design::id("evaluation", "a-chained");
    let content = chained.content.as_mut().unwrap();
    content.base = crate::design::evaluation::StateBase::Evaluation(base.id.clone());
    content.delta.records.points = vec![far];
    assert!(chained.id < base.id);
    ir.design.evaluations.insert(0, chained);
    let key = format!("{holder} {}", vertex_id(&ir, 0));
    let ir = assert_widened_in_deltas(ir, &[key]);
    let [chained, base] = &ir.design.evaluations[..2] else {
        panic!("unexpected branch")
    };
    assert!(chained
        .content
        .as_ref()
        .unwrap()
        .delta
        .records
        .vertices
        .is_empty());
    assert_close(
        delta_vertex_tolerance(&base.content.as_ref().unwrap().delta, 0),
        moved_corner_gap(),
    );
}

fn a_measure(widened: &[(&str, f64)]) -> BTreeMap<String, f64> {
    widened
        .iter()
        .map(|&(vertex, tolerance)| (vertex.to_owned(), tolerance))
        .collect()
}

#[test]
fn settling_stops_unsettled_after_one_measure_more_than_the_geometry_holds_vertices() {
    let mut again = 0;
    let settled = settle(2, a_measure(&[("a", 1.0)]), |_| {
        again += 1;
        Ok(a_measure(&[("a", 1.0 + f64::from(again))]))
    })
    .unwrap();
    assert_eq!(again, 2);
    assert!(!settled.settled);
    assert_eq!(settled.widened, BTreeMap::from([("a".into(), 3.0)]));
}
