// SPDX-License-Identifier: Apache-2.0
use super::{redrawn_pcurves, undrawn_message, with_redrawn_pcurves};
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{pcurve_uv, surface_point_solved};
use crate::eval::model_surface_point_by_id;
use crate::geometry::analytic::{CircleCurve, LineCurve};
use crate::geometry::legacy_cache::{CacheContract, LegacyCache};
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use crate::geometry::pcurve::{CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, RevolutionSurfaceConstruction, SubsetSurfaceConstruction,
};
use crate::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, PcurveId, ProceduralSurfaceId, SurfaceId};
use crate::index::ModelIndex;
use crate::math::{Point2, Point3, Vector3};
use crate::topology::{AnchoredVertexUse, EdgeCarrier, PcurveUse};
use crate::units::{FinitePoint3, FiniteVector, UnitVector3};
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

/// A cube of which the first face lies on the swept surface and has `pcurve` on
/// its first coedge over `range`.
fn swept_face(
    curve: SolvedCurveGeometry,
    definition: ProceduralSurfaceDefinition,
    bounds: Option<[f64; 2]>,
    solved: NurbsSurface,
    pcurve: PcurveGeometry,
    range: [f64; 2],
) -> CadIr {
    let mut ir = crate::examples::unit_cube().expect("a cube");
    let model = &mut ir.geometry;
    model.curves.push(Curve {
        parameter_range: None,
        id: directrix(),
        geometry: CurveGeometry::Solved(curve),
        source_object: None,
    });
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

/// `ir` with `pcurve` as its only parameter-space curve, on the first coedge of
/// the first face over `range`.
fn with_first_pcurve(mut ir: CadIr, pcurve: PcurveGeometry, range: [f64; 2]) -> CadIr {
    let model = &mut ir.geometry;
    let owner = model.faces[0].loops.stated().next().expect("a loop");
    let coedge = model
        .coedges
        .iter_mut()
        .find(|coedge| coedge.owner_loop == *owner)
        .expect("a coedge");
    let id = PcurveId::mint("test:model:pcurve#0").expect("identity grammar");
    coedge.pcurves = vec![PcurveUse {
        pcurve: id.clone(),
        isoparametric: None,
        parameter_range: None,
    }];
    model.pcurves = vec![Pcurve {
        id,
        geometry: pcurve,
        metadata: PcurveMetadata::general(None, FiniteVector::new(range), None),
    }];
    ir
}

/// The largest distance between the curve on the construction and its redrawn
/// image on the solved form, at equal parameters.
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
            surface_point_solved(Standard, solved, own.u, own.v)
                .expect("a point of the solved form")
                .get()
                .distance(expected)
        })
        .fold(0.0, f64::max)
}

/// A half cylinder that a line of 30 mm sweeps, with the height as `u` from 0 to
/// 30 on the construction and from 0 to 1 on the solved form.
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

/// A cylinder that an arc about the origin sweeps along its axis, with the angle
/// as `u`.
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

/// `ir` with the surface of its first face as the support of `definition`, which
/// carries the solved form of that support. The face lies on the result.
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
    model.surfaces.push(Surface {
        id: support.clone(),
        geometry,
        source_object: None,
    });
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
    let ir = over_the_face_surface(crate::examples::unit_cube().expect("a cube"), |support| {
        subset(support, [2.0, 8.0], [3.0, 9.0])
    });
    let drawn = |center| {
        let [center, x, y] = [center, [1.0, 0.0], [0.0, 1.0]].map(|[u, v]| Point2::new(u, v));
        PcurveGeometry::Circle(CirclePcurve::try_new(center, x, y, 1.25).expect("a circle"))
    };
    let ir = with_first_pcurve(ir, drawn([3.0, 3.0]), [0.0, 2.0 * PI]);
    let redrawn = redrawn_pcurves(Standard, &ir, |_, _| true).expect("no resource limit");
    assert_eq!(redrawn.curves[0].geometry, drawn([5.0, 6.0]));
}

/// A subset that is written as a record of its own over the solved form of its
/// support states its limits, and the curves on it, in the parameters of that
/// form.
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

/// `ir` with the curve on its swept face as the image of a vertex of the loop, as
/// a pole has it.
fn at_a_pole(mut ir: CadIr) -> CadIr {
    let model = &mut ir.geometry;
    let coedge = model
        .coedges
        .iter_mut()
        .find(|coedge| !coedge.pcurves.is_empty())
        .expect("a curve on the face");
    let pole = AnchoredVertexUse {
        vertex: model.vertices[0].id.clone(),
        after: coedge.id.clone(),
        pcurves: std::mem::take(&mut coedge.pcurves),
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
