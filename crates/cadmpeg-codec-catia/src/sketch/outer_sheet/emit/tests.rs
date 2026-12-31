use std::collections::HashSet;

use super::emit;
use crate::sketch::outer_sheet::{SheetLine, SheetPlan};
use crate::test_support::{with_entity_limit, with_service_context};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::OrthonormalFrame3;
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

const EPS_POSITION: f64 = 1e-12;

fn triangle(offset: u64, shift: f64, first_id: u32) -> Vec<SheetLine> {
    cycle(
        offset,
        first_id,
        [
            Point2::new(shift, 0.0),
            Point2::new(shift + 4.0, 0.0),
            Point2::new(shift, 3.0),
        ],
    )
}

fn cycle(offset: u64, first_id: u32, points: [Point2; 3]) -> Vec<SheetLine> {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(3)
        .enumerate()
        .map(|(i, (start, end))| {
            let du = end.u - start.u;
            let dv = end.v - start.v;
            let length = du.hypot(dv);
            let direction = Point2::new(du / length, dv / length);
            SheetLine {
                source_offset: offset + u64::try_from(i).expect("small source ordinal"),
                start_id: first_id + u32::try_from(i).expect("small endpoint ordinal"),
                end_id: first_id + u32::try_from((i + 1) % 3).expect("small endpoint ordinal"),
                start,
                end,
                origin: Point2::new(start.u - 2.0 * direction.u, start.v - 2.0 * direction.v),
                direction,
                interval: [2.0, 2.0 + length],
                forward: true,
            }
        })
        .collect()
}

fn plan(components: Vec<Vec<SheetLine>>) -> SheetPlan {
    SheetPlan {
        source_offset: 400,
        origin: Point3::new(0.0, 0.0, 0.0),
        frame: OrthonormalFrame3::IDENTITY,
        v_axis: Vector3::new(0.0, 1.0, 0.0),
        components,
    }
}

fn validate(ir: &mut CadIr, annotations: &AnnotationBuilder) {
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(ir);
    let report =
        cadmpeg_check::validate::validate_neutral_with_annotations(ir, annotations.annotations())
            .expect("validation completes");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn disconnected_cycles_become_separate_open_sheet_bodies() {
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let plans = [plan(vec![triangle(500, 0.0, 10), triangle(600, 10.0, 20)])];
    let count = with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &plans))
        .expect("emit two sheets");
    assert_eq!(count, 2);
    assert_eq!(ir.entity_count(), 42);
    assert_eq!(ir.geometry.points.len(), 6);
    assert_eq!(ir.geometry.vertices.len(), 6);
    assert_eq!(ir.geometry.curves.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 6);
    assert_eq!(ir.geometry.coedges.len(), 6);
    assert_eq!(ir.geometry.surfaces.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 2);
    assert_eq!(ir.geometry.loops.len(), 2);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert!(ir
        .geometry
        .bodies
        .iter()
        .all(|body| body.kind == BodyKind::Sheet
            && ir.geometry.stated_body_regions(&body.id).count() == 1));
    assert!(ir.geometry.shells.iter().all(|shell| ir
        .geometry
        .stated_shell_faces(&shell.id)
        .count()
        == 1));
    assert!(ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.radial_next == coedge.id));
    assert!(annotations.annotations().provenance.is_empty());
    assert!(annotations
        .annotations()
        .exactness()
        .values()
        .all(|note| note.entity() == Exactness::Derived));
    assert!(annotations
        .annotations()
        .provenance
        .values()
        .all(|source| source.stream() == "catia:outer-sketch"));
    validate(&mut ir, &annotations);
}

#[test]
fn reversed_use_preserves_native_line_and_endpoint_parameterization() {
    let mut lines = triangle(500, 0.0, 10);
    let line = &mut lines[0];
    std::mem::swap(&mut line.start_id, &mut line.end_id);
    std::mem::swap(&mut line.start, &mut line.end);
    line.direction = Point2::new(-1.0, 0.0);
    line.origin = Point2::new(6.0, 0.0);
    line.forward = false;
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[plan(vec![lines])]))
        .expect("emit reversed use");
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = ir.geometry.curves[0].geometry
    else {
        panic!("native line carrier")
    };
    assert_eq!(line.origin().get(), Point3::new(6.0, 0.0, 0.0));
    assert_eq!(*line.direction().as_raw(), Vector3::new(-1.0, 0.0, 0.0));
    assert_eq!(
        ir.geometry.curves[0]
            .parameter_range
            .expect("native curve interval")
            .endpoints(),
        [2.0, 6.0]
    );
    let edge = &ir.geometry.edges[0];
    let point = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| candidate.id == *vertex)
            .expect("edge vertex");
        ir.geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("vertex point")
            .position()
            .get()
    };
    assert_eq!(
        point(&edge.ends.as_ref().expect("edge has vertices").start),
        Point3::new(4.0, 0.0, 0.0)
    );
    assert_eq!(
        point(&edge.ends.as_ref().expect("edge has vertices").end),
        Point3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(ir.geometry.coedges[0].sense, Sense::Reversed);
    assert_eq!(ir.geometry.faces[0].sense, Sense::Forward);
    validate(&mut ir, &annotations);
}

#[test]
fn translated_signed_chart_places_points_and_plane_without_reflection() {
    let mut source = plan(vec![triangle(500, 0.0, 10)]);
    source.origin = Point3::new(10.0, -20.0, 30.0);
    source.frame =
        OrthonormalFrame3::new(Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, -1.0))
            .expect("square axes");
    source.v_axis = Vector3::new(-1.0, 0.0, 0.0);
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[source]))
        .expect("emit placed sheet");
    for expected in [
        Point3::new(10.0, -20.0, 30.0),
        Point3::new(10.0, -20.0, 26.0),
        Point3::new(7.0, -20.0, 30.0),
    ] {
        assert!(ir
            .geometry
            .points
            .iter()
            .any(|point| point.position().get().distance(expected) <= EPS_POSITION));
    }
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
        ir.geometry.surfaces[0].geometry
    else {
        panic!("plane carrier")
    };
    assert_eq!(plane.origin().get(), Point3::new(10.0, -20.0, 30.0));
    assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(0.0, 1.0, 0.0));
    validate(&mut ir, &annotations);
}

#[test]
fn entity_budget_refuses_the_complete_batch_before_model_or_annotation_mutation() {
    let plans = [plan(vec![triangle(500, 0.0, 10), triangle(600, 10.0, 20)])];
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let error = with_entity_limit(41, |ctx| emit(ctx, &mut ir, &mut annotations, &plans))
        .expect_err("42 entities exceed the budget");
    assert!(
        matches!(error, CodecError::ResourceLimit(limit) if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities && limit.operation == "admit outer sketch sheet entities")
    );
    assert_eq!(ir.entity_count(), 0);
    assert!(annotations.annotations().provenance.is_empty());
    with_entity_limit(42, |ctx| {
        assert_eq!(
            emit(ctx, &mut ir, &mut annotations, &plans).expect("exact entity budget"),
            2
        );
        assert!(matches!(
            ctx.charge_entities(1, "one more entity"),
            Err(CodecError::ResourceLimit(_))
        ));
    });
}

#[test]
fn invalid_later_component_leaves_prior_model_and_annotations_intact() {
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let first = plan(vec![triangle(500, 0.0, 10)]);
    with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[first]))
        .expect("existing sheet");
    let before_geometry = ir.geometry.clone();
    let before_annotations = annotations.annotations().clone();
    let mut second = plan(vec![triangle(600, 10.0, 20), triangle(700, 20.0, 30)]);
    second.source_offset = 800;
    second.components[1][2].end_id = 99;
    assert_eq!(
        with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[second]))
            .expect("withhold the incomplete candidate"),
        0
    );
    assert_eq!(ir.geometry, before_geometry);
    assert_eq!(*annotations.annotations(), before_annotations);
}

#[test]
fn source_scopes_and_existing_sheets_keep_distinct_entity_identities() {
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let first = plan(vec![triangle(500, 0.0, 10)]);
    let mut second = plan(vec![triangle(500, 0.0, 10)]);
    second.source_offset = 900;
    second.origin = Point3::new(0.0, 0.0, 5.0);
    with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[first]))
        .expect("first sheet");
    let original = ir.geometry.clone();
    with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[second]))
        .expect("second sheet");
    assert_eq!(&ir.geometry.points[..3], original.points.as_slice());
    assert_eq!(&ir.geometry.curves[..3], original.curves.as_slice());
    assert_eq!(&ir.geometry.bodies[..1], original.bodies.as_slice());
    let ids = annotations
        .annotations()
        .exactness()
        .keys()
        .collect::<HashSet<_>>();
    assert_eq!(ids.len(), ir.entity_count());
    validate(&mut ir, &annotations);
}

#[test]
fn every_emitted_arena_refuses_an_existing_identity_before_mutation() {
    use cadmpeg_ir::brep::Topology;

    let plans = [plan(vec![triangle(500, 0.0, 10)])];
    let mut prototype = CadIr::empty();
    with_service_context(|ctx| emit(ctx, &mut prototype, &mut AnnotationBuilder::new(), &plans))
        .expect("authored sheet prototype");
    let geometry = prototype.geometry;
    let mut collisions: [Topology; 11] = std::array::from_fn(|_| Topology::default());
    collisions[0].points = geometry.points;
    collisions[1].vertices = geometry.vertices;
    collisions[2].curves = geometry.curves;
    collisions[3].edges = geometry.edges;
    collisions[4].coedges = geometry.coedges;
    collisions[5].surfaces = geometry.surfaces;
    collisions[6].faces = geometry.faces;
    collisions[7].loops = geometry.loops;
    collisions[8].shells = geometry.shells;
    collisions[9].regions = geometry.regions;
    collisions[10].bodies = geometry.bodies;
    for existing in collisions {
        let mut ir = CadIr::empty();
        ir.geometry = existing;
        let before = ir.geometry.clone();
        let mut annotations = AnnotationBuilder::new();
        let error = with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &plans))
            .expect_err("existing arena identity must be preserved");
        assert!(matches!(error, CodecError::Malformed(_)));
        assert_eq!(ir.geometry, before);
        assert!(annotations.annotations().provenance.is_empty());
    }
}

#[test]
fn overflowing_chart_withholds_its_plan_and_retains_another_valid_plan() {
    let huge = f64::MAX * 0.5;
    let mut overflow = plan(vec![cycle(
        500,
        10,
        [
            Point2::new(0.0, 0.0),
            Point2::new(huge, 0.0),
            Point2::new(0.0, 3.0),
        ],
    )]);
    overflow.origin = Point3::new(f64::MAX * 0.75, 0.0, 0.0);
    assert!(!overflow
        .origin
        .translated(*overflow.frame.reference().as_raw(), huge)
        .is_finite());
    let mut valid = plan(vec![triangle(600, 0.0, 20)]);
    valid.source_offset = 900;
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let bodies = with_entity_limit(21, |ctx| {
        emit(ctx, &mut ir, &mut annotations, &[overflow, valid])
    })
    .expect("geometric overflow withholds one candidate");
    assert_eq!(bodies, 1);
    assert_eq!(ir.entity_count(), 21);
    assert!(annotations.annotations().provenance.is_empty());
    validate(&mut ir, &annotations);
}

#[test]
fn tightened_model_tolerance_withholds_only_the_mismatched_plan() {
    let mut shifted_line = plan(vec![triangle(500, 0.0, 10)]);
    shifted_line.components[0][0].origin.v += 5e-7;
    let mut ordinary_ir = CadIr::empty();
    assert_eq!(
        with_service_context(|ctx| emit(
            ctx,
            &mut ordinary_ir,
            &mut AnnotationBuilder::new(),
            &[shifted_line.clone()]
        ))
        .expect("default tolerance contains the source residual"),
        1
    );
    let mut valid = plan(vec![triangle(600, 10.0, 20)]);
    valid.source_offset = 900;
    let mut ir = CadIr::empty();
    ir.tolerances = cadmpeg_ir::units::Tolerances::new(1e-8, ir.tolerances.angular.get())
        .expect("positive tightened tolerance");
    let mut annotations = AnnotationBuilder::new();
    let count = with_entity_limit(21, |ctx| {
        emit(ctx, &mut ir, &mut annotations, &[shifted_line, valid])
    })
    .expect("the mismatched candidate remains native");
    assert_eq!(count, 1);
    assert_eq!(ir.entity_count(), 21);
    validate(&mut ir, &annotations);
}

#[test]
fn repeated_plans_refuse_staged_identities_before_any_batch_commit() {
    let source = plan(vec![triangle(500, 0.0, 10)]);
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let error =
        with_service_context(|ctx| emit(ctx, &mut ir, &mut annotations, &[source.clone(), source]))
            .expect_err("a prior staged plan already owns these identities");
    assert!(matches!(error, CodecError::Malformed(_)));
    assert_eq!(ir.entity_count(), 0);
    assert!(annotations.annotations().provenance.is_empty());
}
