// SPDX-License-Identifier: Apache-2.0
//! Cone, sphere and torus faces under a transform that is not a similarity:
//! the writer computes their parameter curves, closes each parameter loop at
//! a pole or apex, and writes the support as the exact rational Type 128.

use super::face_coedges;
use super::pcurve_samples;
use super::written;
use crate::test_support::plan_at;
use cadmpeg_test_support::losses::charged;
use cadmpeg_test_support::model::{id, push_edge, push_vertex};
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, LineCurve,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::test_support::decoded_with;
use crate::IgesVersion;

mod boundary_start;
mod loop_periods;

const SECTOR: f64 = PI / 6.0;
const SPHERE_RADIUS: f64 = 10.0;
const CONE_RADIUS: f64 = 10.0;
const CONE_SLOPE: f64 = 0.5;
const TORUS_MAJOR: f64 = 20.0;
const TORUS_MINOR: f64 = 5.0;
const CYLINDER_RADIUS: f64 = 10.0;
const CUT_HEIGHT: f64 = 8.0;
const CUT_SLOPE: f64 = 0.5;
const ON_SURFACE: f64 = 1.0e-7;
const TURN_GAP: f64 = 0.5;
const JOINED: f64 = 1.0e-9;

struct Sheet {
    ir: CadIr,
}

impl Sheet {
    fn new(surface: SolvedSurfaceGeometry) -> Self {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            id(SurfaceId::mint, "surface", "face"),
            SurfaceGeometry::Solved(surface),
        ));
        Self { ir }
    }

    fn loopless(self) -> CadIr {
        self.faced(FaceLoops::unspecified(Vec::new()))
    }

    fn finished(mut self, ring: &[(&str, Sense)]) -> CadIr {
        let geometry = &mut self.ir.geometry;
        for (edge, sense) in ring {
            geometry.coedges.push(Coedge::new(
                id(CoedgeId::mint, "coedge", edge),
                id(LoopId::mint, "loop", "face"),
                id(EdgeId::mint, "edge", edge),
                id(CoedgeId::mint, "coedge", edge),
                *sense,
            ));
        }
        geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", "face"),
            face: id(FaceId::mint, "face", "face"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(
                    ring.iter()
                        .map(|(edge, _)| id(CoedgeId::mint, "coedge", edge))
                        .collect(),
                    Vec::new(),
                )
                .expect("a ring"),
            ),
        });
        self.faced(FaceLoops::classified(
            id(LoopId::mint, "loop", "face"),
            Vec::new(),
        ))
    }

    fn faced(mut self, loops: FaceLoops) -> CadIr {
        let geometry = &mut self.ir.geometry;
        geometry.faces.push(Face::new(
            id(FaceId::mint, "face", "face"),
            id(ShellId::mint, "shell", "sheet"),
            id(SurfaceId::mint, "surface", "face"),
            Sense::Forward,
            loops,
        ));
        geometry.shells.push(Shell::new(
            id(ShellId::mint, "shell", "sheet"),
            id(RegionId::mint, "region", "sheet"),
        ));
        geometry.regions.push(Region::new(
            id(RegionId::mint, "region", "sheet"),
            id(BodyId::mint, "body", "sheet"),
            vec![id(ShellId::mint, "shell", "sheet")],
        ));
        geometry.bodies.push(Body::new(
            id(BodyId::mint, "body", "sheet"),
            BodyKind::Sheet,
        ));
        self.ir.finalize();
        self.ir
    }
}

fn azimuth(angle: f64) -> Vector3 {
    Vector3::new(angle.cos(), angle.sin(), 0.0)
}

fn z_axis() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn origin() -> Point3 {
    Point3::new(0.0, 0.0, 0.0)
}

fn sphere_lune(sweep: f64) -> CadIr {
    let r = SPHERE_RADIUS;
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin(), z_axis(), Vector3::new(1.0, 0.0, 0.0), r)
            .expect("a sphere"),
    ));
    push_vertex(&mut sheet.ir, "south", Point3::new(0.0, 0.0, -r));
    push_vertex(&mut sheet.ir, "north", Point3::new(0.0, 0.0, r));
    for (key, angle) in [("start", 0.0), ("end", sweep)] {
        let meridian = CircleCurve::try_new(
            origin(),
            azimuth(angle).cross(z_axis()),
            Vector3::new(0.0, 0.0, -1.0),
            r,
        )
        .expect("a meridian");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(meridian),
            [0.0, PI],
            ["south", "north"],
        );
    }
    sheet.finished(&[("end", Sense::Forward), ("start", Sense::Reversed)])
}

fn cone_sector(sweep: f64) -> CadIr {
    let apex = Point3::new(0.0, 0.0, -CONE_RADIUS / CONE_SLOPE);
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            CONE_RADIUS,
            1.0,
            CONE_SLOPE.atan(),
        )
        .expect("a cone"),
    ));
    push_vertex(&mut sheet.ir, "apex", apex);
    for (key, angle) in [("start", 0.0), ("end", sweep)] {
        let base = azimuth(angle).scale(CONE_RADIUS);
        push_vertex(
            &mut sheet.ir,
            &format!("base-{key}"),
            Point3::new(base.x, base.y, 0.0),
        );
        let generator = Vector3::new(base.x - apex.x, base.y - apex.y, -apex.z);
        let length = generator.norm();
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Line(
                LineCurve::try_new(apex, generator.scale(1.0 / length)).expect("a generator"),
            ),
            [0.0, length],
            ["apex", &format!("base-{key}")],
        );
    }
    push_edge(
        &mut sheet.ir,
        "arc",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(origin(), z_axis(), Vector3::new(1.0, 0.0, 0.0), CONE_RADIUS)
                .expect("a base circle"),
        ),
        [0.0, sweep],
        ["base-start", "base-end"],
    );
    sheet.finished(&[
        ("end", Sense::Forward),
        ("arc", Sense::Reversed),
        ("start", Sense::Reversed),
    ])
}

fn torus_point(u: f64, v: f64) -> Point3 {
    let rho = TORUS_MINOR.mul_add(v.cos(), TORUS_MAJOR);
    Point3::new(rho * u.cos(), rho * u.sin(), TORUS_MINOR * v.sin())
}

fn torus_patch(sweeps: [f64; 2]) -> CadIr {
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MAJOR,
            TORUS_MINOR,
        )
        .expect("a torus"),
    ));
    for (key, u, v) in [
        ("00", 0.0, 0.0),
        ("10", sweeps[0], 0.0),
        ("01", 0.0, sweeps[1]),
        ("11", sweeps[0], sweeps[1]),
    ] {
        push_vertex(&mut sheet.ir, key, torus_point(u, v));
    }
    for (key, v, ends) in [
        ("low", 0.0, ["00", "10"]),
        ("high", sweeps[1], ["01", "11"]),
    ] {
        let parallel = CircleCurve::try_new(
            Point3::new(0.0, 0.0, TORUS_MINOR * v.sin()),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MINOR.mul_add(v.cos(), TORUS_MAJOR),
        )
        .expect("a parallel");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(parallel),
            [0.0, sweeps[0]],
            ends,
        );
    }
    for (key, u, ends) in [
        ("start", 0.0, ["00", "01"]),
        ("end", sweeps[0], ["10", "11"]),
    ] {
        let centre = azimuth(u).scale(TORUS_MAJOR);
        let meridian = CircleCurve::try_new(
            Point3::new(centre.x, centre.y, 0.0),
            azimuth(u).cross(z_axis()),
            azimuth(u),
            TORUS_MINOR,
        )
        .expect("a meridian");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(meridian),
            [0.0, sweeps[1]],
            ends,
        );
    }
    sheet.finished(&[
        ("low", Sense::Forward),
        ("end", Sense::Forward),
        ("high", Sense::Reversed),
        ("start", Sense::Reversed),
    ])
}

#[derive(Clone, Copy)]
struct Stretch {
    scale: [f64; 3],
    shift: [f64; 3],
}

impl Stretch {
    fn transform(self) -> Option<Transform> {
        let [scale, shift] = [self.scale, self.shift];
        Transform::affine([
            [scale[0], 0.0, 0.0, shift[0]],
            [0.0, scale[1], 0.0, shift[1]],
            [0.0, 0.0, scale[2], shift[2]],
        ])
    }

    fn source(self, point: Point3) -> Point3 {
        Point3::new(
            (point.x - self.shift[0]) / self.scale[0],
            (point.y - self.shift[1]) / self.scale[1],
            (point.z - self.shift[2]) / self.scale[2],
        )
    }
}

const STRETCH: Stretch = Stretch {
    scale: [2.0, 1.0, 1.5],
    shift: [1.0, -2.0, 0.5],
};

const MIRROR_STRETCH: Stretch = Stretch {
    scale: [-2.0, 1.0, 1.5],
    shift: [1.0, -2.0, 0.5],
};

fn read_back(ir: CadIr, stretch: Stretch) -> CadIr {
    let (losses, read) = written_under(ir, stretch, &[]);
    for code in [
        "iges/writer.body-omitted",
        "iges/writer.face-omitted",
        "iges/writer.pcurve-omitted",
    ] {
        assert!(charged(&losses, code).is_empty(), "{losses:#?}");
    }
    read
}

fn boundary(read: &CadIr) -> (Vec<Point3>, Vec<[f64; 2]>) {
    assert_eq!(read.geometry.faces.len(), 1);
    face_boundary(read, &read.geometry.faces[0])
}

fn face_boundary(read: &CadIr, face: &Face) -> (Vec<Point3>, Vec<[f64; 2]>) {
    let geometry = &read.geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face support reads back");
    let support = match &surface.geometry {
        SurfaceGeometry::Solved(solved) => solved,
        SurfaceGeometry::Procedural { cache, .. } => {
            cache.as_ref().expect("the support reads back solved")
        }
    };
    let coedges = face_coedges(read, face);
    for coedge in &coedges {
        assert!(
            !coedge.pcurves.is_empty(),
            "coedge {} reads back with no parameter curve",
            coedge.id
        );
    }
    pcurve_samples(read, support, &coedges, 16)
}

fn assert_parameter_loop_closes(ends: &[[f64; 2]]) {
    for (position, end) in ends.iter().enumerate() {
        assert!(
            ends.iter()
                .enumerate()
                .any(|(other, partner)| other != position
                    && (partner[0] - end[0]).abs() <= JOINED
                    && (partner[1] - end[1]).abs() <= JOINED),
            "the parameter curve end {end:?} meets no other end: {ends:?}"
        );
    }
}

fn within_sector(point: Point3, sweep: f64) -> bool {
    point.x.hypot(point.y) <= ON_SURFACE || {
        let angle = point.y.atan2(point.x);
        (-ON_SURFACE..=sweep + ON_SURFACE).contains(&angle)
    }
}

#[test]
fn a_sphere_lune_under_a_non_uniform_map_closes_its_parameter_loop_at_the_poles() {
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let (points, ends) = boundary(&read_back(sphere_lune(SECTOR), stretch));
        assert_parameter_loop_closes(&ends);
        for point in points.into_iter().map(|point| stretch.source(point)) {
            assert_on_sphere_lune(point);
        }
    }
}

#[track_caller]
fn assert_on_sphere_lune(point: Point3) {
    let radius = point.x.hypot(point.y).hypot(point.z);
    assert!(
        (radius - SPHERE_RADIUS).abs() <= ON_SURFACE,
        "{point:?} lies off the sphere"
    );
    assert!(
        within_sector(point, SECTOR),
        "{point:?} lies outside the lune"
    );
}

#[track_caller]
fn assert_on_cone_sector(point: Point3) {
    let rho = CONE_SLOPE.mul_add(point.z, CONE_RADIUS);
    assert!(
        (point.x.hypot(point.y) - rho).abs() <= ON_SURFACE,
        "{point:?} lies off the cone"
    );
    assert!(
        (-CONE_RADIUS / CONE_SLOPE - ON_SURFACE..=ON_SURFACE).contains(&point.z),
        "{point:?} lies outside the sector heights"
    );
    assert!(
        within_sector(point, SECTOR),
        "{point:?} lies outside the sector"
    );
}

#[test]
fn a_cone_sector_under_a_non_uniform_map_closes_its_parameter_loop_at_the_apex() {
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let (points, ends) = boundary(&read_back(cone_sector(SECTOR), stretch));
        assert_parameter_loop_closes(&ends);
        for point in points.into_iter().map(|point| stretch.source(point)) {
            assert_on_cone_sector(point);
        }
    }
}

#[test]
fn a_torus_patch_under_a_non_uniform_map_writes_its_computed_parameter_curves() {
    let sweeps = [40.0_f64.to_radians(), 60.0_f64.to_radians()];
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let (points, ends) = boundary(&read_back(torus_patch(sweeps), stretch));
        assert_parameter_loop_closes(&ends);
        for point in points.into_iter().map(|point| stretch.source(point)) {
            assert_on_torus_patch(point, sweeps);
        }
    }
}

const IDENTITY: Stretch = Stretch {
    scale: [1.0, 1.0, 1.0],
    shift: [0.0, 0.0, 0.0],
};

fn supported_by(mut ir: CadIr, support: SolvedSurfaceGeometry, sense: Sense) -> CadIr {
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(support);
    ir.geometry.faces[0].sense = sense;
    ir
}

type Case<'a> = (CadIr, SolvedSurfaceGeometry, Sense, &'a dyn Fn(Point3));

#[test]
fn a_face_on_a_signed_support_writes_a_rational_support_in_its_parameters() {
    let sweeps = [40.0_f64.to_radians(), 60.0_f64.to_radians()];
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let torus = |minor| {
        TorusSurface::try_new(origin(), z_axis(), reference, TORUS_MAJOR, minor).expect("a torus")
    };
    let reversed_torus = |minor| {
        let torus = torus(minor);
        SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            torus.center(),
            *torus.frame(),
            torus.major_radius(),
            torus.minor_radius(),
            true,
        ))
    };
    let on_patch = |point| assert_on_torus_patch(point, sweeps);
    let cases: [Case<'_>; 5] = [
        (
            torus_patch(sweeps),
            reversed_torus(TORUS_MINOR),
            Sense::Reversed,
            &on_patch,
        ),
        (
            torus_patch(sweeps),
            reversed_torus(-TORUS_MINOR),
            Sense::Reversed,
            &on_patch,
        ),
        (
            torus_patch(sweeps),
            SolvedSurfaceGeometry::Torus(torus(-TORUS_MINOR)),
            Sense::Forward,
            &on_patch,
        ),
        (
            sphere_lune(SECTOR),
            SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(origin(), z_axis(), reference, -SPHERE_RADIUS)
                    .expect("a sphere"),
            ),
            Sense::Reversed,
            &assert_on_sphere_lune,
        ),
        (
            cone_sector(SECTOR),
            SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(
                    origin(),
                    z_axis().scale(-1.0),
                    reference,
                    CONE_RADIUS,
                    1.0,
                    -CONE_SLOPE.atan(),
                )
                .expect("a cone"),
            ),
            Sense::Forward,
            &assert_on_cone_sector,
        ),
    ];
    for (ir, support, sense, assert_on_face) in cases {
        let read = read_back(supported_by(ir, support, sense), IDENTITY);
        let _ = rational_support(&read);
        let (points, ends) = boundary(&read);
        assert_parameter_loop_closes(&ends);
        for point in points {
            assert_on_face(point);
        }
    }
}

fn cut_point(angle: f64) -> Point3 {
    let (sin, cos) = angle.sin_cos();
    Point3::new(
        CYLINDER_RADIUS * cos,
        CYLINDER_RADIUS * sin,
        (CUT_SLOPE * CYLINDER_RADIUS).mul_add(cos, CUT_HEIGHT),
    )
}

/// The part of a cylinder below the curve `cut`, which runs over the angles from
/// zero to `sweep` and starts and ends at the heights `tops`.
fn cylinder_sector_under(sweep: f64, tops: [f64; 2], cut: SolvedCurveGeometry) -> CadIr {
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            CYLINDER_RADIUS,
        )
        .expect("a cylinder"),
    ));
    for (key, angle, height) in [("start", 0.0, tops[0]), ("end", sweep, tops[1])] {
        let base = azimuth(angle).scale(CYLINDER_RADIUS);
        push_vertex(
            &mut sheet.ir,
            &format!("base-{key}"),
            Point3::new(base.x, base.y, 0.0),
        );
        push_vertex(
            &mut sheet.ir,
            &format!("top-{key}"),
            Point3::new(base.x, base.y, height),
        );
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(base.x, base.y, 0.0), z_axis())
                    .expect("a generator"),
            ),
            [0.0, height],
            [&format!("base-{key}"), &format!("top-{key}")],
        );
    }
    push_edge(
        &mut sheet.ir,
        "bottom",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                origin(),
                z_axis(),
                Vector3::new(1.0, 0.0, 0.0),
                CYLINDER_RADIUS,
            )
            .expect("a base circle"),
        ),
        [0.0, sweep],
        ["base-start", "base-end"],
    );
    push_edge(
        &mut sheet.ir,
        "cut",
        cut,
        [0.0, sweep],
        ["top-start", "top-end"],
    );
    sheet.finished(&[
        ("bottom", Sense::Forward),
        ("end", Sense::Forward),
        ("cut", Sense::Reversed),
        ("start", Sense::Reversed),
    ])
}

fn cut_cylinder_sector(sweep: f64, bottom_pcurve: bool) -> CadIr {
    let stretch = CUT_SLOPE.hypot(1.0);
    let cut = EllipseCurve::try_new(
        Point3::new(0.0, 0.0, CUT_HEIGHT),
        Vector3::new(-CUT_SLOPE / stretch, 0.0, 1.0 / stretch),
        Vector3::new(1.0 / stretch, 0.0, CUT_SLOPE / stretch),
        CYLINDER_RADIUS * stretch,
        CYLINDER_RADIUS,
    )
    .expect("the cut ellipse");
    let mut ir = cylinder_sector_under(
        sweep,
        [0.0, sweep].map(|angle| cut_point(angle).z),
        SolvedCurveGeometry::Ellipse(cut),
    );
    if bottom_pcurve {
        let pcurve = id(PcurveId::mint, "pcurve", "bottom");
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
                    .expect("a unit direction"),
            ),
            metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, sweep]), None),
        });
        ir.geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == id(CoedgeId::mint, "coedge", "bottom"))
            .expect("the bottom coedge")
            .pcurves = vec![PcurveUse {
            isoparametric: Some(true),
            ..PcurveUse::new(pcurve)
        }];
        ir.finalize();
    }
    ir
}

fn written_under(mut ir: CadIr, stretch: Stretch, expected: &[&str]) -> (Vec<LossNote>, CadIr) {
    for body in &mut ir.geometry.bodies {
        body.transform = stretch.transform();
    }
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    (losses, decoded_with(&bytes, expected))
}

fn edge_points(read: &CadIr) -> Vec<Point3> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let mut points = Vec::new();
    for edge in &read.geometry.edges {
        let curve = read
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.carrier.curve())
            .expect("the edge curve reads back");
        let geometry = match &curve.geometry {
            CurveGeometry::Solved(solved) => solved,
            CurveGeometry::Procedural { cache, .. } => {
                cache.as_ref().expect("the edge curve reads back solved")
            }
        };
        let [start, end] = edge
            .param_range()
            .map(FiniteVector::get)
            .expect("a bounded edge");
        for step in 0..=32 {
            let parameter = (f64::from(step) / 32.0).mul_add(end - start, start);
            points.push(
                curve_point(&ctx, geometry, parameter)
                    .expect("a point on the edge")
                    .get(),
            );
        }
    }
    points
}

#[test]
fn a_cylinder_face_under_a_tilted_cut_gets_the_parameter_curves_it_lacks() {
    let sweep = PI / 3.0;
    for (stretch, bottom_pcurve) in [(STRETCH, false), (MIRROR_STRETCH, false), (STRETCH, true)] {
        let (losses, read) = written_under(cut_cylinder_sector(sweep, bottom_pcurve), stretch, &[]);
        for code in [
            "iges/writer.body-omitted",
            "iges/writer.face-omitted",
            "iges/writer.pcurve-omitted",
        ] {
            assert!(charged(&losses, code).is_empty(), "{losses:#?}");
        }
        assert_eq!(read.geometry.faces.len(), 1);
        let support = read
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == read.geometry.faces[0].surface)
            .expect("the face support reads back");
        assert!(
            matches!(
                &support.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                    | SurfaceGeometry::Procedural {
                        cache: Some(SolvedSurfaceGeometry::Nurbs(_)),
                        ..
                    }
            ),
            "the support reads back as {:?}",
            support.geometry
        );
        assert!(read
            .geometry
            .coedges
            .iter()
            .all(|coedge| !coedge.pcurves.is_empty()));
        assert_boundary_in_domain(&read);
        let points = edge_points(&read);
        assert!(!points.is_empty());
        for point in points.into_iter().map(|point| stretch.source(point)) {
            assert!(
                (point.x.hypot(point.y) - CYLINDER_RADIUS).abs() <= ON_SURFACE,
                "{point:?} lies off the cylinder"
            );
            assert!(
                within_sector(point, sweep),
                "{point:?} lies outside the sector"
            );
            let top = (CUT_SLOPE * point.x) + CUT_HEIGHT;
            assert!(
                (-ON_SURFACE..=top + ON_SURFACE).contains(&point.z),
                "{point:?} lies outside the cut sector"
            );
        }
    }
}

fn support_points(read: &CadIr) -> Vec<Point3> {
    let (support, [u_domain, v_domain]) = rational_support(read);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let at =
        |[start, end]: [f64; 2], step: u32| (f64::from(step) / 24.0).mul_add(end - start, start);
    let mut points = Vec::new();
    for u in 0..=24 {
        for v in 0..=24 {
            points.push(
                surface_point(&ctx, support, at(u_domain, u), at(v_domain, v))
                    .expect("a point on the support")
                    .get(),
            );
        }
    }
    points
}

fn rational_support(read: &CadIr) -> (&SolvedSurfaceGeometry, [[f64; 2]; 2]) {
    face_support(read, &read.geometry.faces[0])
}

fn face_support<'a>(read: &'a CadIr, face: &Face) -> (&'a SolvedSurfaceGeometry, [[f64; 2]; 2]) {
    let surface = read
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face support reads back");
    let support = match &surface.geometry {
        SurfaceGeometry::Solved(solved) => solved,
        SurfaceGeometry::Procedural { cache, .. } => {
            cache.as_ref().expect("the support reads back solved")
        }
    };
    let SolvedSurfaceGeometry::Nurbs(nurbs) = support else {
        panic!("the support reads back as {support:?}");
    };
    let domain = |knots: &[f64]| [knots[0], knots[knots.len() - 1]];
    (
        support,
        [
            domain(nurbs.u_knots().as_slice()),
            domain(nurbs.v_knots().as_slice()),
        ],
    )
}

fn assert_boundary_in_domain(read: &CadIr) {
    for face in &read.geometry.faces {
        let (_, domain) = face_support(read, face);
        let (_, ends) = face_boundary(read, face);
        for end in &ends {
            for (value, [low, high]) in end.iter().zip(domain) {
                assert!(
                    (low - ON_SURFACE..=high + ON_SURFACE).contains(value),
                    "the parameter curve end {end:?} lies outside the domain {domain:?}"
                );
            }
        }
    }
}

fn largest_gap(mut angles: Vec<f64>) -> f64 {
    angles.sort_by(f64::total_cmp);
    let wrap = angles.first().map_or(TAU, |first| first + TAU);
    angles
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .chain(angles.last().map(|last| wrap - last))
        .fold(0.0, f64::max)
}

#[test]
fn a_sphere_or_torus_face_that_states_no_loop_covers_its_whole_support() {
    let sphere = Sheet::new(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            SPHERE_RADIUS,
        )
        .expect("a sphere"),
    ))
    .loopless();
    let torus = Sheet::new(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MAJOR,
            TORUS_MINOR,
        )
        .expect("a torus"),
    ))
    .loopless();
    for stretch in [STRETCH, MIRROR_STRETCH] {
        for (ir, circular) in [(sphere.clone(), false), (torus.clone(), true)] {
            let (losses, read) = written_under(ir, stretch, &[]);
            for code in [
                "iges/writer.body-omitted",
                "iges/writer.face-omitted",
                "iges/writer.free-geometry-omitted",
            ] {
                assert!(charged(&losses, code).is_empty(), "{losses:#?}");
            }
            assert_eq!(read.geometry.faces.len(), 1);
            assert!(read.geometry.faces[0].loops.stated().next().is_none());
            let points = support_points(&read)
                .into_iter()
                .map(|point| stretch.source(point))
                .collect::<Vec<_>>();
            let azimuths = points.iter().map(|point| point.y.atan2(point.x)).collect();
            assert!(
                largest_gap(azimuths) <= TURN_GAP,
                "the face misses azimuths"
            );
            if circular {
                for point in &points {
                    let tube = (point.x.hypot(point.y) - TORUS_MAJOR).hypot(point.z);
                    assert!(
                        (tube - TORUS_MINOR).abs() <= ON_SURFACE,
                        "{point:?} lies off the torus"
                    );
                }
                let minor = points
                    .iter()
                    .map(|point| point.z.atan2(point.x.hypot(point.y) - TORUS_MAJOR))
                    .collect();
                assert!(
                    largest_gap(minor) <= TURN_GAP,
                    "the face misses tube angles"
                );
            } else {
                for point in &points {
                    let radius = point.x.hypot(point.y).hypot(point.z);
                    assert!(
                        (radius - SPHERE_RADIUS).abs() <= ON_SURFACE,
                        "{point:?} lies off the sphere"
                    );
                }
                for pole in [SPHERE_RADIUS, -SPHERE_RADIUS] {
                    assert!(
                        points
                            .iter()
                            .any(|point| (point.z - pole).abs() <= ON_SURFACE),
                        "the face misses the pole at z = {pole}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_cylinder_face_that_states_no_loop_is_dropped_for_its_unbounded_domain() {
    let ir = Sheet::new(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            CYLINDER_RADIUS,
        )
        .expect("a cylinder"),
    ))
    .loopless();
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("the document is written");
    let omitted = charged(&plan.report().losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:#?}");
    assert!(
        omitted[0].contains("test:model:face#face")
            && omitted[0].contains("states no loop has no finite domain"),
        "{omitted:#?}"
    );
}

fn parameter_line(
    ir: &mut CadIr,
    key: &str,
    origin: [f64; 2],
    direction: [f64; 2],
    length: f64,
) -> PcurveUse {
    let pcurve = id(PcurveId::mint, "pcurve", key);
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(origin[0], origin[1]),
                Point2::new(direction[0], direction[1]),
            )
            .expect("a unit direction"),
        ),
        metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, length]), None),
    });
    PcurveUse {
        isoparametric: Some(true),
        ..PcurveUse::new(pcurve)
    }
}

/// A curve that rises in proportion to its angle about a cylinder, to rounding.
fn helix(sweep: f64, rise: [f64; 2]) -> NurbsCurve {
    const SPANS: u32 = 64;
    let step = sweep / f64::from(SPANS);
    let arm = 4.0 / 3.0 * (step / 4.0).tan();
    let mut knots = vec![0.0];
    let mut points = Vec::new();
    for span in 0..SPANS {
        let start = f64::from(span) * step;
        let end = start + step;
        let height = |angle: f64| (rise[1] - rise[0]).mul_add(angle / sweep, rise[0]);
        let place = |angle: f64, along: f64, height: f64| {
            let (sin, cos) = angle.sin_cos();
            Point3::new(
                CYLINDER_RADIUS * (cos - along * sin),
                CYLINDER_RADIUS * (sin + along * cos),
                height,
            )
        };
        if span == 0 {
            points.push(place(start, 0.0, height(start)));
        }
        points.push(place(start, arm, height(start + step / 3.0)));
        points.push(place(end, -arm, height(end - step / 3.0)));
        points.push(place(end, 0.0, height(end)));
        knots.extend([start; 3]);
    }
    knots.extend([sweep; 4]);
    NurbsCurve::from_lanes(3, knots, points, None, false).expect("a helix")
}

const HELIX_SWEEP: f64 = PI / 3.0;
const HELIX_RISE: [f64; 2] = [6.0, 9.0];
const HELIX_SLOPE: f64 = (HELIX_RISE[1] - HELIX_RISE[0]) / HELIX_SWEEP;

/// The sector of a cylinder below a helix, with a parameter line on each
/// coedge of `stated`, drawn `turns` turns away.
fn sector_under_helix(stated: &[&str], turns: f64) -> CadIr {
    let (sweep, rise) = (HELIX_SWEEP, HELIX_RISE);
    let mut ir = cylinder_sector_under(sweep, rise, SolvedCurveGeometry::Nurbs(helix(sweep, rise)));
    for (key, [u, v], direction, length) in [
        ("bottom", [0.0, 0.0], [1.0, 0.0], sweep),
        ("start", [0.0, 0.0], [0.0, 1.0], rise[0]),
        ("end", [sweep, 0.0], [0.0, 1.0], rise[1]),
        ("cut", [0.0, rise[0]], [1.0, HELIX_SLOPE], sweep),
    ] {
        if !stated.contains(&key) {
            continue;
        }
        let place = [turns.mul_add(2.0 * PI, u), v];
        let mut use_ = parameter_line(&mut ir, key, place, direction, length);
        use_.isoparametric = None;
        let coedge = id(CoedgeId::mint, "coedge", key);
        let coedge = (ir.geometry.coedges.iter_mut())
            .find(|stated| stated.id == coedge)
            .expect("the coedge");
        if coedge.sense == Sense::Reversed {
            use_.parameter_range =
                Some(DirectedParameterRange::new([length, 0.0]).expect("a range"));
        }
        coedge.pcurves = vec![use_];
    }
    ir.finalize();
    ir
}

fn assert_trimmed_below_helix(ir: &CadIr, stretch: Stretch) {
    let (losses, read) = written_under(ir.clone(), stretch, &[]);
    for code in ["iges/writer.pcurve-omitted", "iges/writer.face-omitted"] {
        assert!(charged(&losses, code).is_empty(), "{losses:#?}");
    }
    assert!(read
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
    assert_boundary_in_domain(&read);
    let (points, ends) = boundary(&read);
    assert_parameter_loop_closes(&ends);
    for point in points.into_iter().map(|point| stretch.source(point)) {
        assert!(
            (point.x.hypot(point.y) - CYLINDER_RADIUS).abs() <= ON_SURFACE,
            "{point:?} lies off the cylinder"
        );
        let top = HELIX_SLOPE.mul_add(point.y.atan2(point.x), HELIX_RISE[0]);
        assert!(
            (-ON_SURFACE..=top + ON_SURFACE).contains(&point.z),
            "{point:?} lies above the helix"
        );
    }
}

#[test]
fn a_cylinder_face_under_a_helix_keeps_all_its_parameter_curves() {
    let ir = sector_under_helix(&["bottom", "start", "end", "cut"], 0.0);
    for stretch in [IDENTITY, STRETCH, MIRROR_STRETCH] {
        assert_trimmed_below_helix(&ir, stretch);
    }
}

#[test]
fn a_spline_edge_of_a_cylinder_face_gets_a_parameter_curve() {
    assert_trimmed_below_helix(&sector_under_helix(&[], 0.0), IDENTITY);
}

#[test]
fn a_missing_parameter_curve_joins_the_stated_ones() {
    for stated in [&["cut"][..], &["bottom", "start", "end"], &["start", "cut"]] {
        for turns in [0.0, 2.0] {
            assert_trimmed_below_helix(&sector_under_helix(stated, turns), IDENTITY);
        }
    }
}

fn sphere_lune_with_pole_uses(sweep: f64) -> CadIr {
    let mut ir = sphere_lune(sweep);
    let half = PI / 2.0;
    let end = parameter_line(&mut ir, "end", [sweep, -half], [0.0, 1.0], PI);
    let start = parameter_line(&mut ir, "start", [0.0, half], [0.0, -1.0], PI);
    let north = parameter_line(&mut ir, "north", [sweep, half], [-1.0, 0.0], sweep);
    let south = parameter_line(&mut ir, "south", [0.0, -half], [1.0, 0.0], sweep);
    for (key, pcurve) in [("end", end), ("start", start)] {
        ir.geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == id(CoedgeId::mint, "coedge", key))
            .expect("the lune coedge")
            .pcurves = vec![pcurve];
    }
    let coedges = vec![
        id(CoedgeId::mint, "coedge", "end"),
        id(CoedgeId::mint, "coedge", "start"),
    ];
    let vertex_uses = vec![
        AnchoredVertexUse {
            pcurves: vec![north],
            ..AnchoredVertexUse::new(
                id(VertexId::mint, "vertex", "north"),
                id(CoedgeId::mint, "coedge", "end"),
            )
        },
        AnchoredVertexUse {
            pcurves: vec![south],
            ..AnchoredVertexUse::new(
                id(VertexId::mint, "vertex", "south"),
                id(CoedgeId::mint, "coedge", "start"),
            )
        },
    ];
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(coedges, vertex_uses).expect("a ring"));
    ir.finalize();
    ir
}

fn sphere_lune_with_pole_edges(sweep: f64) -> CadIr {
    let mut ir = sphere_lune_with_pole_uses(sweep);
    let half = PI / 2.0;
    let against = parameter_line(&mut ir, "against", [sweep, -half], [-1.0, 0.0], sweep);
    let mut ring = Vec::new();
    let mut uses = ir.geometry.loops[0].anchored_vertex_uses().to_vec();
    uses[1].pcurves = vec![against];
    for (use_, (key, sense)) in uses
        .into_iter()
        .zip([("north", Sense::Forward), ("south", Sense::Reversed)])
    {
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(use_.vertex.clone(), use_.vertex)),
            ..Edge::new(id(EdgeId::mint, "edge", key), EdgeCarrier::unbounded(None))
        });
        ir.geometry.coedges.push(Coedge {
            pcurves: use_.pcurves,
            ..Coedge::new(
                id(CoedgeId::mint, "coedge", key),
                id(LoopId::mint, "loop", "face"),
                id(EdgeId::mint, "edge", key),
                id(CoedgeId::mint, "coedge", key),
                sense,
            )
        });
        ring.extend([use_.after, id(CoedgeId::mint, "coedge", key)]);
    }
    ir.geometry
        .pcurves
        .retain(|pcurve| pcurve.id != id(PcurveId::mint, "pcurve", "south"));
    ir.geometry.loops[0]
        .replace_ring(ring, Vec::new())
        .expect("a ring");
    ir.finalize();
    ir
}

#[test]
fn an_edge_without_a_curve_at_a_pole_is_written_as_a_use_of_its_vertex() {
    for stretch in [MIRROR_STRETCH, UNMOVED] {
        let read = read_back(sphere_lune_with_pole_edges(SECTOR), stretch);
        assert_eq!(read.geometry.loops[0].anchored_vertex_uses().len(), 2);
        assert_lune_boundary(&read, stretch);
    }
}

#[test]
fn a_pole_edge_whose_curve_is_one_point_is_written_as_a_use_of_its_vertex() {
    let mut ir = sphere_lune_with_pole_edges(SECTOR);
    for (key, height) in [("north", SPHERE_RADIUS), ("south", -SPHERE_RADIUS)] {
        let point = DegenerateCurve::try_new(Point3::new(0.0, 0.0, height)).expect("a point");
        let curve = id(CurveId::mint, "curve", key);
        ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(point)),
        ));
        ir.geometry
            .edges
            .iter_mut()
            .find(|edge| edge.id == id(EdgeId::mint, "edge", key))
            .expect("the pole edge")
            .carrier = EdgeCarrier::unbounded(Some(curve));
    }
    ir.finalize();
    let (losses, read) = written_under(ir, UNMOVED, &[]);
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    assert_eq!(read.geometry.loops[0].anchored_vertex_uses().len(), 2);
}

#[test]
fn a_vertex_just_beside_its_curve_keeps_its_face() {
    for (gap, faces) in [(3.0e-4, 1), (0.5, 0)] {
        let mut ir = sphere_lune(SECTOR);
        let north = ir
            .geometry
            .points
            .iter_mut()
            .find(|point| point.position().get().z > 0.0)
            .expect("the north point");
        *north = Point::new(
            north.id.clone(),
            FinitePoint3::new(Point3::new(0.0, 0.0, SPHERE_RADIUS + gap)).expect("finite"),
            None,
        );
        let (losses, read) = written_under(ir, UNMOVED, &[]);
        assert_eq!(read.geometry.faces.len(), faces, "{gap}: {losses:#?}");
    }
}

#[test]
fn a_pole_edge_within_a_tolerance_in_force_is_written_as_a_use_of_its_vertex() {
    type Widen = fn(&mut CadIr, cadmpeg_ir::scalar::PositiveLength);
    const OFF_POLE: f64 = 0.02;
    const WIDE: f64 = 0.05;
    let mut ir = sphere_lune_with_pole_edges(SECTOR);
    ir.geometry
        .pcurves
        .retain(|pcurve| pcurve.id != id(PcurveId::mint, "pcurve", "north"));
    let latitude = PI / 2.0 - OFF_POLE / SPHERE_RADIUS;
    parameter_line(&mut ir, "north", [SECTOR, latitude], [-1.0, 0.0], SECTOR);
    ir.finalize();
    let (losses, _) = written_under(ir.clone(), UNMOVED, &[]);
    assert_eq!(charged(&losses, "iges/writer.face-omitted").len(), 1);

    let wide = cadmpeg_ir::scalar::PositiveLength::new(WIDE);
    let widened: [(&str, Widen); 5] = [
        ("document", |ir, wide| ir.tolerances.linear = wide),
        ("face", |ir, wide| {
            ir.geometry.faces[0].tolerance = Some(wide);
        }),
        ("edge", |ir, wide| {
            for edge in &mut ir.geometry.edges {
                if edge.curve().is_none() {
                    edge.tolerance = Some(wide);
                }
            }
        }),
        ("vertex", |ir, wide| {
            for vertex in &mut ir.geometry.vertices {
                vertex.tolerance = Some(wide);
            }
        }),
        ("parameter curve", |ir, wide| {
            let north = ir
                .geometry
                .pcurves
                .iter_mut()
                .find(|pcurve| pcurve.id == id(PcurveId::mint, "pcurve", "north"))
                .expect("the north line");
            north.metadata = PcurveMetadata::general(
                None,
                north.parameter_range(),
                Some(FitTolerance::try_new(wide.get()).expect("a tolerance")),
            );
        }),
    ];
    for (owner, widen) in widened {
        let mut ir = ir.clone();
        widen(&mut ir, wide.expect("a tolerance"));
        let (losses, read) = written_under(ir, UNMOVED, &[]);
        assert!(
            charged(&losses, "iges/writer.face-omitted").is_empty(),
            "{owner}: {losses:#?}"
        );
        assert_eq!(
            read.geometry.loops[0].anchored_vertex_uses().len(),
            2,
            "{owner}"
        );
        // The tolerance of one face or curve does not raise Global field 19,
        // so the vertex use goes without the curve that needs it.
        let covered = !matches!(owner, "face" | "parameter curve");
        assert_eq!(read.tolerances.linear.get() >= WIDE, covered, "{owner}");
        assert_eq!(
            charged(&losses, "iges/writer.pcurve-omitted").is_empty(),
            covered,
            "{owner}: {losses:#?}"
        );
    }
}

#[test]
fn a_pole_edge_whose_parameter_curve_states_no_interval_keeps_its_face() {
    let mut ir = sphere_lune_with_pole_edges(SECTOR);
    let north = ir
        .geometry
        .pcurves
        .iter_mut()
        .find(|pcurve| pcurve.id == id(PcurveId::mint, "pcurve", "north"))
        .expect("the north line");
    north.metadata = PcurveMetadata::general(None, None, None);
    let (losses, read) = written_under(ir, UNMOVED, &[]);
    assert!(charged(&losses, "iges/writer.face-omitted").is_empty());
    assert_eq!(charged(&losses, "iges/writer.pcurve-omitted").len(), 1);
    let [loop_] = &read.geometry.loops[..] else {
        panic!("one loop reads back");
    };
    let pcurves = loop_
        .anchored_vertex_uses()
        .iter()
        .map(|use_| use_.pcurves.len())
        .collect::<Vec<_>>();
    assert_eq!(pcurves, [0, 1]);
}

fn cap_within_an_edge_without_a_curve(latitude: f64) -> CadIr {
    let sphere = SphereSurface::try_new(
        origin(),
        z_axis(),
        Vector3::new(1.0, 0.0, 0.0),
        SPHERE_RADIUS,
    );
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Sphere(sphere.expect("a sphere")));
    let [height, radius] = [latitude.sin(), latitude.cos()].map(|share| SPHERE_RADIUS * share);
    push_vertex(&mut sheet.ir, "rim", Point3::new(radius, 0.0, height));
    let rim = id(VertexId::mint, "vertex", "rim");
    sheet.ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(rim.clone(), rim)),
        ..Edge::new(
            id(EdgeId::mint, "edge", "rim"),
            EdgeCarrier::unbounded(None),
        )
    });
    let mut ir = sheet.finished(&[("rim", Sense::Forward)]);
    let line = parameter_line(&mut ir, "rim", [0.0, latitude], [1.0, 0.0], TAU);
    ir.geometry.coedges[0].pcurves = vec![line];
    ir.finalize();
    ir
}

#[test]
fn a_closed_edge_without_a_curve_away_from_a_pole_leaves_its_face_out() {
    let (losses, read) = written_under(cap_within_an_edge_without_a_curve(0.5), UNMOVED, &[]);
    let omitted = charged(&losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 1, "{losses:#?}");
    assert!(omitted[0].contains("carrier-less edge"), "{omitted:#?}");
    assert!(read.geometry.faces.is_empty());
}

fn ordered_uses(read: &CadIr) -> Vec<[Point2; 2]> {
    let geometry = &read.geometry;
    let face = &geometry.faces[0];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let ends = |pcurve_use: &PcurveUse| {
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == pcurve_use.pcurve)
            .expect("the parameter curve reads back");
        let range = pcurve_use.parameter_range.map_or_else(
            || {
                pcurve
                    .parameter_range()
                    .expect("a bounded parameter curve")
                    .get()
            },
            DirectedParameterRange::endpoints,
        );
        range.map(|parameter| {
            pcurve_uv(&ctx, &pcurve.geometry, parameter)
                .expect("a parameter point")
                .get()
        })
    };
    let mut ordered = Vec::new();
    for loop_ in face
        .loops
        .stated()
        .filter_map(|id| geometry.loops.iter().find(|loop_| loop_.id == *id))
    {
        for coedge_id in loop_.coedges() {
            let coedge = geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *coedge_id)
                .expect("the loop coedge reads back");
            ordered.extend(coedge.pcurves.iter().map(ends));
            for vertex_use in loop_
                .anchored_vertex_uses()
                .iter()
                .filter(|vertex_use| vertex_use.after == *coedge_id)
            {
                ordered.extend(vertex_use.pcurves.iter().map(ends));
            }
        }
    }
    ordered
}

#[test]
fn a_reflected_sphere_lune_moves_each_pole_use_to_the_coedge_that_arrives_at_its_pole() {
    let mirror = Stretch {
        scale: [-1.0, 1.0, 1.0],
        shift: [1.0, -2.0, 0.5],
    };
    for stretch in [MIRROR_STRETCH, mirror] {
        let read = read_back(sphere_lune_with_pole_uses(SECTOR), stretch);
        assert_lune_boundary(&read, stretch);
    }
}

fn assert_lune_boundary(read: &CadIr, stretch: Stretch) {
    let uses = ordered_uses(read);
    assert_eq!(uses.len(), 4, "{uses:?}");
    for (position, [_, end]) in uses.iter().enumerate() {
        let [next, _] = uses[(position + 1) % uses.len()];
        assert!(
            (next.u - end.u).abs() <= JOINED && (next.v - end.v).abs() <= JOINED,
            "use {position} ends at {end:?} and the next starts at {next:?}: {uses:?}"
        );
    }
    let (points, _) = boundary(read);
    for point in points.into_iter().map(|point| stretch.source(point)) {
        let radius = point.x.hypot(point.y).hypot(point.z);
        assert!(
            (radius - SPHERE_RADIUS).abs() <= ON_SURFACE,
            "{point:?} lies off the sphere"
        );
        assert!(
            within_sector(point, SECTOR),
            "{point:?} lies outside the lune"
        );
    }
}

const BAND_LOW: f64 = 5.0 * PI / 6.0;

fn torus_band_across_the_seam() -> CadIr {
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MAJOR,
            TORUS_MINOR,
        )
        .expect("a torus"),
    ));
    let high = TAU - BAND_LOW;
    for (key, v) in [("lower", BAND_LOW), ("upper", high)] {
        push_vertex(&mut sheet.ir, key, torus_point(0.0, v));
        let parallel = CircleCurve::try_new(
            Point3::new(0.0, 0.0, TORUS_MINOR * v.sin()),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MINOR.mul_add(v.cos(), TORUS_MAJOR),
        )
        .expect("a parallel");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(parallel),
            [0.0, TAU],
            [key, key],
        );
    }
    let lower = parameter_line(&mut sheet.ir, "lower", [0.0, BAND_LOW], [1.0, 0.0], TAU);
    let upper = parameter_line(&mut sheet.ir, "upper", [TAU, high - TAU], [-1.0, 0.0], TAU);
    let mut loops = Vec::new();
    for (key, sense, pcurve) in [
        ("lower", Sense::Forward, lower),
        ("upper", Sense::Reversed, upper),
    ] {
        let geometry = &mut sheet.ir.geometry;
        geometry.coedges.push(Coedge {
            pcurves: vec![pcurve],
            ..Coedge::new(
                id(CoedgeId::mint, "coedge", key),
                id(LoopId::mint, "loop", key),
                id(EdgeId::mint, "edge", key),
                id(CoedgeId::mint, "coedge", key),
                sense,
            )
        });
        geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", key),
            face: id(FaceId::mint, "face", "face"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![id(CoedgeId::mint, "coedge", key)], Vec::new()).expect("a ring"),
            ),
        });
        loops.push(id(LoopId::mint, "loop", key));
    }
    sheet.faced(FaceLoops::unspecified(loops))
}

#[test]
fn a_torus_band_across_the_tube_seam_takes_its_domain_from_the_side_its_loops_bound() {
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let points = source_support_points(torus_band_across_the_seam(), stretch);
        let mut tube_angles = Vec::new();
        for point in &points {
            let radial = point.x.hypot(point.y) - TORUS_MAJOR;
            assert!(
                (radial.hypot(point.z) - TORUS_MINOR).abs() <= ON_SURFACE,
                "{point:?} lies off the torus"
            );
            let tube = point.z.atan2(radial);
            assert!(
                tube.abs() >= BAND_LOW - ON_SURFACE,
                "{point:?} at tube angle {tube} lies outside the band"
            );
            tube_angles.push(tube);
        }
        for bound in [BAND_LOW, -BAND_LOW] {
            assert!(
                tube_angles
                    .iter()
                    .any(|tube| (tube - bound).abs() <= ON_SURFACE),
                "the support misses the parallel at tube angle {bound}"
            );
        }
        assert_every_azimuth(&points);
    }
}

#[track_caller]
fn source_support_points(ir: CadIr, stretch: Stretch) -> Vec<Point3> {
    let read = read_back(ir, stretch);
    assert_eq!(read.geometry.faces.len(), 1);
    support_points(&read)
        .into_iter()
        .map(|point| stretch.source(point))
        .collect()
}

#[track_caller]
fn assert_every_azimuth(points: &[Point3]) {
    let azimuths = points.iter().map(|point| point.y.atan2(point.x)).collect();
    assert!(
        largest_gap(azimuths) <= TURN_GAP,
        "the face misses azimuths"
    );
}

#[track_caller]
fn assert_on_torus_patch(point: Point3, sweeps: [f64; 2]) {
    let tube = (point.x.hypot(point.y) - TORUS_MAJOR).hypot(point.z);
    assert!(
        (tube - TORUS_MINOR).abs() <= ON_SURFACE,
        "{point:?} lies off the torus"
    );
    assert!(
        within_sector(point, sweeps[0]),
        "{point:?} lies outside the patch"
    );
    assert!(
        (-ON_SURFACE..=TORUS_MINOR * sweeps[1].sin() + ON_SURFACE).contains(&point.z),
        "{point:?} lies outside the patch"
    );
}

const UNMOVED: Stretch = Stretch {
    scale: [1.0, 1.0, 1.0],
    shift: [0.0, 0.0, 0.0],
};

fn sphere_lune_with_covering_pole_uses(sweep: f64) -> CadIr {
    let mut ir = sphere_lune_with_pole_uses(sweep);
    let half = PI / 2.0;
    let length = sweep + 2.0;
    let mut north = parameter_line(
        &mut ir,
        "north-long",
        [sweep + 1.0, half],
        [-1.0, 0.0],
        length,
    );
    north.parameter_range = Some(DirectedParameterRange::new([1.0, 1.0 + sweep]).expect("a range"));
    let mut south = parameter_line(
        &mut ir,
        "south-long",
        [sweep + 1.0, -half],
        [-1.0, 0.0],
        length,
    );
    south.parameter_range = Some(DirectedParameterRange::new([1.0 + sweep, 1.0]).expect("a range"));
    let LoopBoundary::Ring(ring) = &ir.geometry.loops[0].boundary else {
        panic!("the lune loop is a ring");
    };
    let mut vertex_uses = ring.vertex_uses().to_vec();
    vertex_uses[0].pcurves = vec![north];
    vertex_uses[1].pcurves = vec![south];
    let coedges = ring.coedges().to_vec();
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(coedges, vertex_uses).expect("a ring"));
    ir.geometry.pcurves.retain(|pcurve| {
        pcurve.id != id(PcurveId::mint, "pcurve", "north")
            && pcurve.id != id(PcurveId::mint, "pcurve", "south")
    });
    ir.finalize();
    ir
}

#[test]
fn a_pole_use_over_part_of_its_parameter_curve_writes_only_the_part_it_covers() {
    for stretch in [UNMOVED, STRETCH, MIRROR_STRETCH] {
        let read = read_back(sphere_lune_with_covering_pole_uses(SECTOR), stretch);
        assert_lune_boundary(&read, stretch);
    }
}

const NEAR_RANGE_GAP: f64 = 1.0e-12;

#[test]
fn a_use_almost_equal_to_the_range_of_its_parameter_curve_keeps_the_curve() {
    let mut ir = sphere_lune_with_pole_uses(SECTOR);
    ir.geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id == id(CoedgeId::mint, "coedge", "end"))
        .expect("the lune coedge")
        .pcurves[0]
        .parameter_range =
        Some(DirectedParameterRange::new([0.0, PI + NEAR_RANGE_GAP]).expect("a range"));
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let read = read_back(ir.clone(), stretch);
        assert_lune_boundary(&read, stretch);
    }
}

fn ring_loop(
    ir: &mut CadIr,
    [key, face, edge]: [&str; 3],
    sense: Sense,
    pcurve: PcurveUse,
) -> LoopId {
    let geometry = &mut ir.geometry;
    geometry.coedges.push(Coedge {
        pcurves: vec![pcurve],
        ..Coedge::new(
            id(CoedgeId::mint, "coedge", key),
            id(LoopId::mint, "loop", key),
            id(EdgeId::mint, "edge", edge),
            id(CoedgeId::mint, "coedge", key),
            sense,
        )
    });
    geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop", key),
        face: id(FaceId::mint, "face", face),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id(CoedgeId::mint, "coedge", key)], Vec::new()).expect("a ring"),
        ),
    });
    id(LoopId::mint, "loop", key)
}

const BAND_HEIGHT: f64 = 8.0;

fn cylinder_band_across_two_periods() -> CadIr {
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            CYLINDER_RADIUS,
        )
        .expect("a cylinder"),
    ));
    for (key, height) in [("lower", 0.0), ("upper", BAND_HEIGHT)] {
        push_vertex(
            &mut sheet.ir,
            key,
            Point3::new(CYLINDER_RADIUS, 0.0, height),
        );
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, height),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            CYLINDER_RADIUS,
        )
        .expect("a circle");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(circle),
            [0.0, TAU],
            [key, key],
        );
    }
    let lower = parameter_line(&mut sheet.ir, "lower", [0.0, 0.0], [1.0, 0.0], TAU);
    let upper = parameter_line(
        &mut sheet.ir,
        "upper",
        [2.0 * TAU, BAND_HEIGHT],
        [-1.0, 0.0],
        TAU,
    );
    let loops = vec![
        ring_loop(
            &mut sheet.ir,
            ["lower", "face", "lower"],
            Sense::Forward,
            lower,
        ),
        ring_loop(
            &mut sheet.ir,
            ["upper", "face", "upper"],
            Sense::Reversed,
            upper,
        ),
    ];
    sheet.faced(FaceLoops::unspecified(loops))
}

#[test]
fn a_face_whose_loops_lie_one_turn_apart_moves_them_into_one_period() {
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let points = source_support_points(cylinder_band_across_two_periods(), stretch);
        for point in &points {
            assert!(
                (point.x.hypot(point.y) - CYLINDER_RADIUS).abs() <= ON_SURFACE,
                "{point:?} lies off the cylinder"
            );
            assert!(
                (-ON_SURFACE..=BAND_HEIGHT + ON_SURFACE).contains(&point.z),
                "{point:?} lies outside the band"
            );
        }
        for height in [0.0, BAND_HEIGHT] {
            assert!(
                points
                    .iter()
                    .any(|point| (point.z - height).abs() <= ON_SURFACE),
                "the support misses the circle at height {height}"
            );
        }
        assert_every_azimuth(&points);
    }
}

const SECOND_BAND_HIGH: f64 = PI / 2.0;

fn torus_bands_on_a_common_parallel() -> CadIr {
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            origin(),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MAJOR,
            TORUS_MINOR,
        )
        .expect("a torus"),
    ));
    for (key, v) in [
        ("lower", BAND_LOW),
        ("common", -BAND_LOW),
        ("upper", SECOND_BAND_HIGH),
    ] {
        push_vertex(&mut sheet.ir, key, torus_point(0.0, v));
        let parallel = CircleCurve::try_new(
            Point3::new(0.0, 0.0, TORUS_MINOR * v.sin()),
            z_axis(),
            Vector3::new(1.0, 0.0, 0.0),
            TORUS_MINOR.mul_add(v.cos(), TORUS_MAJOR),
        )
        .expect("a parallel");
        push_edge(
            &mut sheet.ir,
            key,
            SolvedCurveGeometry::Circle(parallel),
            [0.0, TAU],
            [key, key],
        );
    }
    let ir = &mut sheet.ir;
    let lower = parameter_line(ir, "lower", [0.0, BAND_LOW], [1.0, 0.0], TAU);
    let common = parameter_line(ir, "common", [0.0, -BAND_LOW], [1.0, 0.0], TAU);
    let upper = parameter_line(ir, "upper", [TAU, SECOND_BAND_HIGH], [-1.0, 0.0], TAU);
    let mut backward = common.clone();
    backward.parameter_range = Some(DirectedParameterRange::new([TAU, 0.0]).expect("a range"));
    let first = vec![
        ring_loop(ir, ["lower", "face", "lower"], Sense::Forward, lower),
        ring_loop(
            ir,
            ["common-first", "face", "common"],
            Sense::Reversed,
            backward,
        ),
    ];
    let second = vec![
        ring_loop(
            ir,
            ["common-second", "second", "common"],
            Sense::Forward,
            common,
        ),
        ring_loop(ir, ["upper", "second", "upper"], Sense::Reversed, upper),
    ];
    for (coedge, next) in [
        ("common-first", "common-second"),
        ("common-second", "common-first"),
    ] {
        ir.geometry
            .coedges
            .iter_mut()
            .find(|record| record.id == id(CoedgeId::mint, "coedge", coedge))
            .expect("the common coedge")
            .radial_next = id(CoedgeId::mint, "coedge", next);
    }
    let mut ir = sheet.faced(FaceLoops::unspecified(first));
    let mut face = ir.geometry.faces[0].clone();
    face.id = id(FaceId::mint, "face", "second");
    face.loops = FaceLoops::unspecified(second);
    ir.geometry.faces.push(face);
    ir.finalize();
    ir
}

fn tube_angles_between_loops(read: &CadIr, stretch: Stretch) -> Vec<f64> {
    let geometry = &read.geometry;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    geometry
        .faces
        .iter()
        .map(|face| {
            let surface = geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .expect("the face support reads back");
            let support = match &surface.geometry {
                SurfaceGeometry::Solved(solved) => solved,
                SurfaceGeometry::Procedural { cache, .. } => {
                    cache.as_ref().expect("the support reads back solved")
                }
            };
            let middles = face
                .loops
                .stated()
                .map(|loop_id| {
                    let loop_ = geometry
                        .loops
                        .iter()
                        .find(|loop_| loop_.id == *loop_id)
                        .expect("the face loop reads back");
                    let coedge = geometry
                        .coedges
                        .iter()
                        .find(|coedge| coedge.id == loop_.coedges()[0])
                        .expect("the loop coedge reads back");
                    let pcurve = geometry
                        .pcurves
                        .iter()
                        .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
                        .expect("the parameter curve reads back");
                    let [start, end] = pcurve
                        .parameter_range()
                        .expect("a bounded parameter curve")
                        .get();
                    pcurve_uv(&ctx, &pcurve.geometry, 0.5 * (start + end))
                        .expect("a parameter point")
                        .get()
                })
                .collect::<Vec<_>>();
            assert_eq!(middles.len(), 2, "{middles:?}");
            let point = surface_point(
                &ctx,
                support,
                0.5 * (middles[0].u + middles[1].u),
                0.5 * (middles[0].v + middles[1].v),
            )
            .expect("a point on the support")
            .get();
            let point = stretch.source(point);
            let radial = point.x.hypot(point.y) - TORUS_MAJOR;
            point.z.atan2(radial)
        })
        .collect()
}

#[test]
fn faces_that_place_a_common_parameter_curve_at_different_periods_each_write_their_own() {
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let read = read_back(torus_bands_on_a_common_parallel(), stretch);
        assert_eq!(read.geometry.faces.len(), 2);
        let tubes = tube_angles_between_loops(&read, stretch);
        assert!(
            tubes.iter().any(|tube| tube.abs() > BAND_LOW),
            "no face lies across the tube seam: {tubes:?}"
        );
        assert!(
            tubes
                .iter()
                .any(|tube| (-BAND_LOW..SECOND_BAND_HIGH).contains(tube)),
            "no face lies between its common and upper parallels: {tubes:?}"
        );
    }
}

const CAP_LATITUDE: f64 = PI / 6.0;

fn sphere_cap() -> CadIr {
    let r = SPHERE_RADIUS;
    let mut sheet = Sheet::new(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin(), z_axis(), Vector3::new(1.0, 0.0, 0.0), r)
            .expect("a sphere"),
    ));
    let height = r * CAP_LATITUDE.sin();
    let radius = r * CAP_LATITUDE.cos();
    push_vertex(&mut sheet.ir, "seam", Point3::new(radius, 0.0, height));
    let parallel = CircleCurve::try_new(
        Point3::new(0.0, 0.0, height),
        z_axis(),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .expect("a parallel");
    push_edge(
        &mut sheet.ir,
        "parallel",
        SolvedCurveGeometry::Circle(parallel),
        [0.0, TAU],
        ["seam", "seam"],
    );
    let line = parameter_line(
        &mut sheet.ir,
        "parallel",
        [0.0, CAP_LATITUDE],
        [1.0, 0.0],
        TAU,
    );
    let loops = vec![ring_loop(
        &mut sheet.ir,
        ["parallel", "face", "parallel"],
        Sense::Forward,
        line,
    )];
    sheet.faced(FaceLoops::unspecified(loops))
}

#[test]
fn a_sphere_cap_with_a_stated_parameter_curve_reaches_its_pole() {
    let r = SPHERE_RADIUS;
    let height = r * CAP_LATITUDE.sin();
    for stretch in [STRETCH, MIRROR_STRETCH] {
        let read = read_back(sphere_cap(), stretch);
        assert_eq!(read.geometry.faces.len(), 1);
        let points = support_points(&read)
            .into_iter()
            .map(|point| stretch.source(point))
            .collect::<Vec<_>>();
        for point in &points {
            assert!(
                (point.x.hypot(point.y).hypot(point.z) - r).abs() <= ON_SURFACE,
                "{point:?} lies off the sphere"
            );
            assert!(
                point.z >= height - ON_SURFACE,
                "{point:?} lies south of the cap"
            );
        }
        assert!(
            points.iter().any(|point| (point.z - r).abs() <= ON_SURFACE),
            "the support misses the pole"
        );
        let (boundary_points, _) = boundary(&read);
        for point in boundary_points
            .into_iter()
            .map(|point| stretch.source(point))
        {
            assert!(
                (point.z - height).abs() <= ON_SURFACE,
                "{point:?} lies off the parallel"
            );
        }
    }
}

#[test]
fn a_restated_support_gives_its_new_curves_ids_that_no_curve_has() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let restate = |ir: &CadIr| {
        let (restated, ..) =
            crate::writer::rational_support::rational_analytic_supports(&ctx, ir, |_| true)
                .expect("the support is restated");
        restated.into_owned()
    };
    let mut checked = 0;
    for ir in vec![
        sphere_lune(1.0),
        sphere_lune(5.0),
        cone_sector(5.0),
        torus_patch([5.0, 5.0]),
        cut_cylinder_sector(5.0, false),
        cut_cylinder_sector(5.0, true),
        sphere_lune_with_pole_uses(1.0),
        sphere_lune_with_pole_uses(5.0),
        sector_under_helix(&["bottom", "start", "end", "cut"], 0.0),
        sector_under_helix(&["bottom", "start", "end", "cut"], 1.0),
        sector_under_helix(&[], 1.0),
        torus_band_across_the_seam(),
        cylinder_band_across_two_periods(),
        loop_periods::cylinder_band([0.0, 0.0], Some([[-0.1, 0.1], [3.0, 5.0]]), true, false),
        loop_periods::cylinder_band([0.0, PI], None, true, false),
    ] {
        let (stated, _) = crate::writer::exact::state_pcurves(&ctx, &ir, |_| true)
            .expect("the curves are stated");
        let mut stated = stated.into_owned();
        let first = restate(&stated);
        let Some(made) = first.geometry.pcurves.iter().find(|pcurve| {
            pcurve.id.as_str().starts_with("iges:writer:pcurve#")
                && stated
                    .geometry
                    .pcurves
                    .iter()
                    .all(|old| old.id != pcurve.id)
        }) else {
            continue;
        };
        checked += 1;
        let mut taken = stated.geometry.pcurves[0].clone();
        taken.id = made.id.clone();
        stated.geometry.pcurves.push(taken);
        let second = restate(&stated);
        let mut ids = BTreeSet::new();
        for pcurve in &second.geometry.pcurves {
            assert!(
                ids.insert(pcurve.id.as_str()),
                "two curves have {}",
                pcurve.id
            );
        }
    }
    assert!(checked > 0, "no fixture makes a curve");
}
