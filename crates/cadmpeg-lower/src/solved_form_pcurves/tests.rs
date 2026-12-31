// SPDX-License-Identifier: Apache-2.0
use super::{redrawn_pcurves, undrawn_message, with_redrawn_pcurves};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::legacy_cache::{CacheContract, LegacyCache};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, RevolutionSurfaceConstruction, SubsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, UnitVector3};
use cadmpeg_ir::topology::{AnchoredVertexUse, EdgeCarrier, PcurveUse};
use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, PI};

const RADIUS: f64 = 10.0;
/// The distance that 1e-6 radian makes at [`RADIUS`], and rounding.
const ON_CURVE: f64 = 1.1e-5;

fn axis() -> UnitVector3 {
    UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("a unit axis")
}

fn origin() -> Point3 {
    Point3::new(0.0, 0.0, 0.0)
}

fn directrix() -> CurveId {
    CurveId::mint("test:model:curve#directrix").expect("identity grammar")
}

fn line(origin: [f64; 2], direction: [f64; 2]) -> PcurveGeometry {
    let [origin, direction] = [origin, direction].map(|[u, v]| Point2::new(u, v));
    PcurveGeometry::Line(LinePcurve::try_new(origin, direction).expect("a line"))
}

fn swept_face(
    curve: SolvedCurveGeometry,
    definition: ProceduralSurfaceDefinition,
    bounds: Option<[f64; 2]>,
    solved: NurbsSurface,
    pcurve: PcurveGeometry,
    range: [f64; 2],
) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("a cube");
    let model = &mut ir.geometry;
    model
        .curves
        .push(Curve::new(directrix(), CurveGeometry::Solved(curve)));
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#side").expect("identity grammar");
    model.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        bounds.map(|[start, end]| {
            RecordBounds::try_new([Some(start), Some(end), None, None]).expect("finite bounds")
        }),
    ));
    let face = &model.faces[0];
    let surface = model
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == face.surface)
        .expect("the face surface");
    surface.geometry = SurfaceGeometry::Procedural {
        construction,
        cache: Some(SolvedSurfaceGeometry::Nurbs(solved)),
    };
    with_first_pcurve(ir, pcurve, range)
}

fn with_first_pcurve(mut ir: CadIr, pcurve: PcurveGeometry, range: [f64; 2]) -> CadIr {
    let model = &mut ir.geometry;
    let owner = model.faces[0].loops.stated().next().expect("a loop");
    let coedge = model
        .coedges
        .iter_mut()
        .find(|coedge| coedge.owner_loop == *owner)
        .expect("a coedge");
    let id = PcurveId::mint("test:model:pcurve#0").expect("identity grammar");
    coedge.pcurves = vec![PcurveUse::new(id.clone())];
    model.pcurves = vec![Pcurve {
        id,
        geometry: pcurve,
        metadata: PcurveMetadata::general(None, FiniteVector::new(range), None),
    }];
    ir
}

fn largest_gap(ir: &CadIr) -> f64 {
    let redrawn = redrawn_pcurves(Standard, ir, |_, _| true).expect("no resource limit");
    let ([redrawn], []) = (redrawn.curves.as_slice(), redrawn.undrawn.as_slice()) else {
        panic!("{redrawn:?}");
    };
    let index = ModelIndex::build(ir);
    let source = &ir.geometry.pcurves[0];
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == ir.geometry.faces[0].surface)
        .expect("the face surface");
    let solved = surface.geometry.solved().expect("a solved form");
    let [start, end] = source.parameter_range().expect("a range").get();
    (0..=40)
        .map(|step| {
            let parameter = (end - start).mul_add(f64::from(step) / 40.0, start);
            let [native, own] = [source, redrawn].map(|pcurve| {
                pcurve_uv(Standard, &pcurve.geometry, parameter)
                    .expect("a pcurve point")
                    .get()
            });
            let expected =
                model_surface_point_by_id(Standard, &index, &surface.id, native.u, native.v)
                    .expect("a point of the construction")
                    .get();
            surface_point(Standard, solved, own.u, own.v)
                .expect("a point of the solved form")
                .get()
                .distance(expected)
        })
        .fold(0.0, f64::max)
}

fn revolved_line(pcurve: PcurveGeometry, range: [f64; 2]) -> CadIr {
    let start = Point3::new(RADIUS, 0.0, 0.0);
    let profile = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![start, Point3::new(RADIUS, 0.0, 30.0)],
        },
        false,
    )
    .expect("a profile");
    let turn = RationalArc::circular([0.0, PI], [0.0, PI]).expect("a half turn");
    swept_face(
        SolvedCurveGeometry::Line(LineCurve::try_new(start, *axis().as_raw()).expect("a line")),
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                directrix(),
                (FinitePoint3::new(origin()).expect("an origin"), axis()),
                [0.0, PI],
                None,
                Some([0.0, 1.0]),
                false,
                None,
            )
            .expect("a revolution"),
        ),
        Some([0.0, 30.0]),
        NurbsSurface::revolved(&profile, origin(), axis(), turn, false).expect("a half cylinder"),
        pcurve,
        range,
    )
}

#[test]
fn a_ruling_between_the_knots_stays_a_line_at_its_angle() {
    let ir = revolved_line(line([0.0, PI / 8.0], [1.0, 0.0]), [0.0, 30.0]);
    let redrawn = redrawn_pcurves(Standard, &ir, |_, _| true).expect("no resource limit");
    assert!(matches!(
        redrawn.curves[0].geometry,
        PcurveGeometry::Line(_)
    ));
    assert!(largest_gap(&ir) < 1.0e-12);
}

#[test]
fn an_arc_across_the_knots_keeps_the_parameter_of_its_edge() {
    let ir = revolved_line(line([12.0, 0.0], [0.0, 1.0]), [PI / 8.0, 0.9 * PI]);
    assert!(largest_gap(&ir) < ON_CURVE);
}

#[test]
fn a_circle_in_the_parameters_keeps_its_points() {
    let circle = CirclePcurve::try_new(
        Point2::new(12.0, FRAC_PI_2),
        Point2::new(1.0, 0.0),
        Point2::new(0.0, 1.0),
        1.25,
    )
    .expect("a circle");
    let ir = revolved_line(PcurveGeometry::Circle(circle), [0.25, 5.0]);
    assert!(largest_gap(&ir) < ON_CURVE);
}

#[test]
fn a_transposed_turn_in_degrees_keeps_its_points() {
    let start = Point3::new(RADIUS, 0.0, 0.0);
    let profile = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 30.0, 30.0],
        NurbsPoles3::Polynomial {
            points: vec![start, Point3::new(RADIUS, 0.0, 30.0)],
        },
        false,
    )
    .expect("a profile");
    let turn = RationalArc::circular([0.0, PI], [0.0, 180.0]).expect("a half turn");
    let mut solved =
        NurbsSurface::revolved(&profile, origin(), axis(), turn, false).expect("a half cylinder");
    solved.transpose_parameter_axes();
    let ir = swept_face(
        SolvedCurveGeometry::Line(LineCurve::try_new(start, *axis().as_raw()).expect("a line")),
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                directrix(),
                (FinitePoint3::new(origin()).expect("an origin"), axis()),
                [0.0, PI],
                Some([0.0, 180.0]),
                None,
                true,
                None,
            )
            .expect("a revolution"),
        ),
        None,
        solved,
        line([20.0, 3.0], [1.0, 0.1]),
        [0.0, 150.0],
    );
    assert!(largest_gap(&ir) < ON_CURVE);
}

fn extruded_arc(solved_arc: &NurbsCurve, angles: [f64; 2]) -> CadIr {
    let circle = CircleCurve::try_new(
        origin(),
        *axis().as_raw(),
        Vector3::new(1.0, 0.0, 0.0),
        RADIUS,
    )
    .expect("a circle");
    let direction = Vector3::new(0.0, 0.0, 30.0);
    swept_face(
        SolvedCurveGeometry::Circle(circle),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(directrix(), Some(angles), direction, None, None)
                .expect("an extrusion"),
        ),
        None,
        NurbsSurface::extruded(solved_arc, direction, [0.0, 1.0]).expect("a cylinder"),
        line([angles[0] + 0.3, 0.2], [1.0, 0.1]),
        [0.0, 2.0],
    )
}

#[test]
fn a_curve_along_an_extruded_arc_keeps_its_points() {
    let angles = [PI / 6.0, 7.0 * PI / 6.0];
    let arc = RationalArc::circular(angles, angles)
        .expect("a half turn")
        .curve(
            origin(),
            Vector3::new(RADIUS, 0.0, 0.0),
            Vector3::new(0.0, RADIUS, 0.0),
        )
        .expect("an arc");
    assert!(largest_gap(&extruded_arc(&arc, angles)) < ON_CURVE);
}

fn over_the_face_surface(
    mut ir: CadIr,
    definition: impl FnOnce(SurfaceId) -> ProceduralSurfaceDefinition,
) -> CadIr {
    let support = SurfaceId::mint("test:model:surface#support").expect("identity grammar");
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#over").expect("identity grammar");
    let model = &mut ir.geometry;
    let face_surface = model.faces[0].surface.clone();
    let surface = model
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == face_surface)
        .expect("the face surface");
    let over = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: surface.geometry.solved().cloned(),
    };
    let geometry = std::mem::replace(&mut surface.geometry, over);
    model.surfaces.push(Surface::new(support.clone(), geometry));
    model.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        definition(support),
        None,
    ));
    ir
}

fn subset(support: SurfaceId, u: [f64; 2], v: [f64; 2]) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Subset(
        SubsetSurfaceConstruction::try_new(support, [u, v], None, None, None).expect("a subset"),
    )
}

#[test]
fn a_curve_on_a_part_of_a_swept_surface_keeps_its_points() {
    let ir = over_the_face_surface(
        revolved_line(line([2.0, 0.1], [4.0, 0.55]), [0.0, 4.0]),
        |support| subset(support, [25.0, 5.0], [PI / 8.0, 0.9 * PI]),
    );
    assert!(largest_gap(&ir) < ON_CURVE);
}

#[test]
fn a_curve_within_boundary_curves_on_a_swept_surface_keeps_its_points() {
    let ir = over_the_face_surface(
        revolved_line(line([12.0, 0.0], [0.0, 1.0]), [PI / 8.0, 0.9 * PI]),
        |support| ProceduralSurfaceDefinition::CurveBounded {
            support,
            boundaries: Vec::new(),
            boundary_pcurves: Vec::new(),
            implicit_outer: true,
        },
    );
    assert!(largest_gap(&ir) < ON_CURVE);
}

#[test]
fn a_circle_on_a_part_of_a_plane_stays_a_circle() {
    let ir = over_the_face_surface(
        cadmpeg_ir::examples::unit_cube().expect("a cube"),
        |support| subset(support, [2.0, 8.0], [3.0, 9.0]),
    );
    let drawn = |center| {
        let [center, x, y] = [center, [1.0, 0.0], [0.0, 1.0]].map(|[u, v]| Point2::new(u, v));
        PcurveGeometry::Circle(CirclePcurve::try_new(center, x, y, 1.25).expect("a circle"))
    };
    let ir = with_first_pcurve(ir, drawn([3.0, 3.0]), [0.0, 2.0 * PI]);
    let redrawn = redrawn_pcurves(Standard, &ir, |_, _| true).expect("no resource limit");
    assert_eq!(redrawn.curves[0].geometry, drawn([5.0, 6.0]));
}

#[test]
fn a_part_that_is_written_over_a_solved_form_keeps_its_place() {
    let ir = over_the_face_surface(
        revolved_line(line([2.0, 0.1], [4.0, 0.55]), [0.0, 4.0]),
        |support| subset(support, [25.0, 5.0], [PI / 8.0, 0.9 * PI]),
    );
    let redrawn = redrawn_pcurves(Standard, &ir, |_, definition| {
        !matches!(definition, ProceduralSurfaceDefinition::Subset(_))
    })
    .expect("no resource limit");
    let mut written = ir.clone();
    assert!(redrawn.apply(&mut written).is_empty());
    let support = written
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id.as_str() == "test:model:surface#support")
        .expect("the support");
    let solved = support.geometry.solved().cloned().expect("a solved form");
    support.geometry = SurfaceGeometry::Solved(solved);
    let at = |ir: &CadIr, parameter: f64| {
        let drawn = pcurve_uv(Standard, &ir.geometry.pcurves[0].geometry, parameter)
            .expect("a pcurve point")
            .get();
        let surface = &ir.geometry.faces[0].surface;
        model_surface_point_by_id(Standard, &ModelIndex::build(ir), surface, drawn.u, drawn.v)
            .expect("a point of the subset")
            .get()
    };
    for step in 0..=40 {
        let parameter = 0.1 * f64::from(step);
        let gap = at(&ir, parameter).distance(at(&written, parameter));
        assert!(gap < ON_CURVE, "{gap} mm at {parameter}");
    }
}

#[test]
fn a_solved_form_that_states_no_arc_keeps_its_curves() {
    let angles = [0.0, FRAC_PI_2];
    let points = [0.0, FRAC_PI_2 / 2.0, FRAC_PI_2]
        .map(|angle| Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), 0.0));
    let knots = vec![0.0, 0.0, 0.0, FRAC_PI_2, FRAC_PI_2, FRAC_PI_2];
    let poles = NurbsPoles3::Polynomial {
        points: points.to_vec(),
    };
    let fitted = NurbsCurve::new(2, knots, poles, false).expect("a fitted arc");
    let ir = extruded_arc(&fitted, angles);
    let (restated, undrawn) =
        with_redrawn_pcurves(Standard, Cow::Borrowed(&ir)).expect("no resource limit");
    assert!(matches!(restated, Cow::Borrowed(_)));
    assert!(undrawn.is_empty());
}

#[test]
fn a_surface_that_is_written_as_its_construction_keeps_its_curves() {
    let ir = revolved_line(line([0.0, PI / 8.0], [1.0, 0.0]), [0.0, 30.0]);
    let redrawn = redrawn_pcurves(Standard, &ir, |_, _| false).expect("no resource limit");
    assert!(redrawn.is_empty());
}

#[test]
fn bounds_beside_a_cache_contract_trim_and_keep_the_parameter() {
    let profile = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![origin(), Point3::new(RADIUS, 0.0, 0.0)],
        },
        false,
    )
    .expect("a profile");
    let direction = Vector3::new(0.0, 0.0, 30.0);
    let extrusion = |cache| {
        let ir = swept_face(
            SolvedCurveGeometry::Nurbs(profile.clone()),
            ProceduralSurfaceDefinition::Extrusion(
                ExtrusionSurfaceConstruction::try_new(
                    directrix(),
                    Some([0.0, 1.0]),
                    direction,
                    None,
                    cache,
                )
                .expect("an extrusion"),
            ),
            Some([0.25, 0.75]),
            NurbsSurface::extruded(&profile, direction, [0.0, 1.0]).expect("a plane"),
            line([0.25, 0.0], [0.0, 1.0]),
            [0.0, 1.0],
        );
        let surface = &ir.geometry.faces[0].surface;
        let start =
            model_surface_point_by_id(Standard, &ModelIndex::build(&ir), surface, 0.25, 0.0)
                .expect("a point of the construction")
                .get();
        let redrawn = redrawn_pcurves(Standard, &ir, |_, _| true).expect("no resource limit");
        (start, redrawn.curves.len())
    };
    let contract = CacheContract::Legacy {
        cache: LegacyCache::try_new(0.0).expect("a tolerance"),
    };
    let trimmed = Point3::new(0.25 * RADIUS, 0.0, 0.0);
    assert_eq!(extrusion(Some(contract)), (trimmed, 0));
    assert_eq!(extrusion(None), (origin(), 1));
}

fn at_a_pole(mut ir: CadIr) -> CadIr {
    let model = &mut ir.geometry;
    let coedge = model
        .coedges
        .iter_mut()
        .find(|coedge| !coedge.pcurves.is_empty())
        .expect("a curve on the face");
    let pole = AnchoredVertexUse {
        pcurves: std::mem::take(&mut coedge.pcurves),
        ..AnchoredVertexUse::new(model.vertices[0].id.clone(), coedge.id.clone())
    };
    let boundary = model
        .loops
        .iter_mut()
        .find(|boundary| boundary.id == coedge.owner_loop)
        .expect("a loop");
    let ring = boundary.coedges().to_vec();
    boundary.replace_ring(ring, vec![pole]).expect("a ring");
    ir
}

#[test]
fn a_curve_at_a_pole_is_redrawn() {
    let ir = at_a_pole(revolved_line(line([30.0, 0.0], [0.0, 1.0]), [0.0, PI]));
    assert!(largest_gap(&ir) < ON_CURVE);
}

#[test]
fn a_curve_without_an_image_is_removed_with_its_uses() {
    let on_an_edge = revolved_line(line([12.0, 0.0], [1.0, 0.1]), [0.0, 5.0]);
    for mut ir in [on_an_edge.clone(), at_a_pole(on_an_edge)] {
        ir.geometry.pcurves[0].metadata = PcurveMetadata::general(None, None, None);
        for edge in &mut ir.geometry.edges {
            edge.carrier = EdgeCarrier::unbounded(edge.curve().cloned());
        }
        let (restated, undrawn) =
            with_redrawn_pcurves(Standard, Cow::Borrowed(&ir)).expect("no resource limit");
        assert_eq!(undrawn, [ir.geometry.pcurves[0].id.clone()]);
        let model = &restated.geometry;
        assert!(model.pcurves.is_empty());
        assert!(model.coedges.iter().all(|coedge| coedge.pcurves.is_empty()));
        assert!(model
            .loops
            .iter()
            .all(|boundary| boundary.vertex_pcurves().next().is_none()));
        let message = undrawn_message("Test", &undrawn).expect("a message");
        assert!(message.contains(undrawn[0].as_str()), "{message}");
    }
}

#[test]
fn a_shared_pcurve_on_two_different_arcs_is_redrawn_for_each_chart() {
    let mut ir = revolved_line(line([15.0, 0.0], [0.0, 1.0]), [0.0, PI]);
    let shared_id = ir.geometry.pcurves[0].id.clone();
    let profile2 = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![
                Point3::new(RADIUS, 0.0, 0.0),
                Point3::new(RADIUS, 0.0, 30.0),
            ],
        },
        false,
    )
    .expect("a profile");
    let turn2 = RationalArc::circular([0.0, FRAC_PI_2], [0.0, FRAC_PI_2]).expect("quarter turn");
    let directrix2 = CurveId::mint("test:model:curve#directrix2").expect("id");
    ir.geometry.curves.push(Curve::new(
        directrix2.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(RADIUS, 0.0, 0.0), *axis().as_raw()).expect("a line"),
        )),
    ));
    let construction2 = ProceduralSurfaceId::mint("test:model:construction#side2").expect("id");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction2.clone(),
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                directrix2,
                (FinitePoint3::new(origin()).expect("an origin"), axis()),
                [0.0, FRAC_PI_2],
                None,
                Some([0.0, 1.0]),
                false,
                None,
            )
            .expect("a revolution"),
        ),
        Some(RecordBounds::try_new([Some(0.0), Some(30.0), None, None]).expect("bounds")),
    ));
    let second_surface = ir.geometry.faces[1].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == second_surface)
        .expect("second surface")
        .geometry = SurfaceGeometry::Procedural {
        construction: construction2,
        cache: Some(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::revolved(&profile2, origin(), axis(), turn2, false)
                .expect("quarter cylinder"),
        )),
    };
    let loop2 = ir.geometry.faces[1]
        .loops
        .stated()
        .next()
        .expect("loop2")
        .clone();
    ir.geometry
        .coedges
        .iter_mut()
        .find(|c| c.owner_loop == loop2)
        .expect("coedge2")
        .pcurves = vec![PcurveUse::new(shared_id)];
    let (restated, undrawn) =
        with_redrawn_pcurves(Standard, Cow::Borrowed(&ir)).expect("no resource limit");
    assert!(undrawn.is_empty(), "{undrawn:?}");
    let index_before = ModelIndex::build(&ir);
    let pcurve_before = &ir.geometry.pcurves[0];
    for face_idx in [0, 1] {
        let surface_id = &ir.geometry.faces[face_idx].surface;
        let loop_id = ir.geometry.faces[face_idx].loops.stated().next().unwrap();
        let coedge = restated
            .geometry
            .coedges
            .iter()
            .find(|c| c.owner_loop == *loop_id && !c.pcurves.is_empty())
            .expect("coedge with pcurve");
        let used_id = &coedge.pcurves[0].pcurve;
        let redrawn = restated
            .geometry
            .pcurves
            .iter()
            .find(|p| p.id == *used_id)
            .expect("redrawn pcurve");
        let solved = restated
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == *surface_id)
            .unwrap()
            .geometry
            .solved()
            .unwrap();
        let mut max_gap = 0.0_f64;
        for step in 0..=20 {
            let t = PI * f64::from(step) / 20.0;
            let native = pcurve_uv(Standard, &pcurve_before.geometry, t)
                .unwrap()
                .get();
            let own = pcurve_uv(Standard, &redrawn.geometry, t).unwrap().get();
            let expected =
                model_surface_point_by_id(Standard, &index_before, surface_id, native.u, native.v)
                    .unwrap()
                    .get();
            let actual = surface_point(Standard, solved, own.u, own.v).unwrap().get();
            max_gap = max_gap.max(actual.distance(expected));
        }
        assert!(max_gap < ON_CURVE, "face {face_idx} gap: {max_gap}");
    }
}

#[test]
fn apply_reports_removed_uses_without_dropping_first_chart_pcurve() {
    use super::{ReboundOwner, RedrawnPcurves};

    let mut ir = revolved_line(line([15.0, 0.0], [0.0, 1.0]), [0.0, 1.0]);
    let shared_id = ir.geometry.pcurves[0].id.clone();
    let loop0 = ir.geometry.faces[0].loops.stated().next().unwrap().clone();
    let coedge0 = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.owner_loop == loop0)
        .unwrap()
        .id
        .clone();
    let loop1 = ir.geometry.faces[1].loops.stated().next().unwrap().clone();
    let coedge1 = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.owner_loop == loop1)
        .unwrap()
        .id
        .clone();
    ir.geometry
        .coedges
        .iter_mut()
        .find(|c| c.id == coedge1)
        .unwrap()
        .pcurves = vec![PcurveUse::new(shared_id.clone())];

    let redrawn = RedrawnPcurves {
        removed_uses: vec![(ReboundOwner::Coedge(coedge1.clone()), 0, shared_id.clone())],
        ..RedrawnPcurves::default()
    };
    let reported = redrawn.apply(&mut ir);
    assert_eq!(reported, vec![shared_id.clone()]);
    assert!(ir.geometry.pcurves.iter().any(|p| p.id == shared_id));
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .find(|c| c.id == coedge0)
            .unwrap()
            .pcurves
            .len(),
        1
    );
    assert!(ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == coedge1)
        .unwrap()
        .pcurves
        .is_empty());
}

#[test]
fn a_shared_pcurve_on_a_charted_surface_and_a_plane_keeps_the_plane_curve() {
    let mut ir = revolved_line(line([15.0, 0.0], [0.0, 1.0]), [0.0, PI]);
    let shared_id = ir.geometry.pcurves[0].id.clone();
    let original_geometry = ir.geometry.pcurves[0].geometry.clone();
    let plane_surface = ir.geometry.faces[1].surface.clone();
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == plane_surface)
        .unwrap()
        .geometry
        .procedural_construction()
        .is_none());
    let loop_plane = ir.geometry.faces[1].loops.stated().next().unwrap().clone();
    ir.geometry
        .coedges
        .iter_mut()
        .find(|c| c.owner_loop == loop_plane)
        .unwrap()
        .pcurves = vec![PcurveUse::new(shared_id.clone())];
    let (restated, undrawn) =
        with_redrawn_pcurves(Standard, Cow::Borrowed(&ir)).expect("no resource limit");
    assert!(undrawn.is_empty(), "{undrawn:?}");
    let plane_coedge = restated
        .geometry
        .coedges
        .iter()
        .find(|c| c.owner_loop == loop_plane && !c.pcurves.is_empty())
        .unwrap();
    assert_eq!(plane_coedge.pcurves[0].pcurve, shared_id);
    assert_eq!(
        restated
            .geometry
            .pcurves
            .iter()
            .find(|p| p.id == shared_id)
            .unwrap()
            .geometry,
        original_geometry,
        "plane's shared pcurve must not be overwritten in place"
    );
    let rev_loop = ir.geometry.faces[0].loops.stated().next().unwrap().clone();
    let rev_coedge = restated
        .geometry
        .coedges
        .iter()
        .find(|c| c.owner_loop == rev_loop && !c.pcurves.is_empty())
        .unwrap();
    assert_ne!(rev_coedge.pcurves[0].pcurve, shared_id);
}
