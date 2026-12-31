// SPDX-License-Identifier: Apache-2.0
//! Document builders, measure shorthands and the decode context that the
//! crate's own tests measure with.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, LineCurve,
    PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
    PcurveNurbsPoles, PolarHarmonicPcurve,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralSurfaceId,
    RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
    PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::report::MeasureReport;
use crate::select::Selection;
use crate::session::{MeasureError, MeasureInput, MeasureOptions, Measurer};

pub(crate) fn service_context() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    DecodeContext::from_root_bytes(&[], arena, &DecodePolicy::service())
        .expect("empty test input fits the service policy")
        .0
}

pub(crate) fn try_measure(
    ir: &CadIr,
    selection: &Selection,
) -> Result<MeasureReport, MeasureError> {
    let ctx = service_context();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    Measurer::new(input, MeasureOptions::default()).measure(&ctx, selection)
}

pub(crate) fn add_curve(ir: &mut CadIr, name: &str, geometry: SolvedCurveGeometry) -> CurveId {
    let id = CurveId::mint(format!("test:model:curve#{name}")).unwrap();
    ir.geometry
        .curves
        .push(Curve::new(id.clone(), CurveGeometry::Solved(geometry)));
    id
}

pub(crate) fn measure(ir: &CadIr, selection: &Selection) -> MeasureReport {
    let ctx = service_context();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let report = Measurer::new(input, MeasureOptions::default())
        .measure(&ctx, selection)
        .expect("measurement completes");
    ctx.finish_session().expect("session stays unrefused");
    report
}

pub(crate) fn value(quantity: &crate::value::Quantity<crate::value::Scalar>) -> f64 {
    match quantity {
        crate::value::Quantity::Measured(measured) => measured.value().value.get(),
        crate::value::Quantity::Unavailable(unavailable) => panic!(
            "expected a measured value, got the unavailable reason {}",
            unavailable.reason().code()
        ),
    }
}

pub(crate) const TEST_ABSOLUTE_FLOOR: f64 = 1.0e-9;

pub(crate) fn assert_measured(
    quantity: &crate::value::Quantity<crate::value::Scalar>,
    expected: f64,
    scale: f64,
) {
    let computed = value(quantity);
    let numeric = quantity
        .measured()
        .map_or(0.0, |measured| measured.numeric_error().get());
    let allowed = numeric + TEST_ABSOLUTE_FLOOR * expected.abs().max(scale);
    assert!(
        (computed - expected).abs() <= allowed,
        "the measured value lies within its allowance of the expected value"
    );
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) origin: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) reference: [f64; 3],
}

impl Frame {
    pub(crate) const fn z_up(origin: [f64; 3]) -> Self {
        Self {
            origin,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
        }
    }

    fn vectors(self) -> (Point3, Vector3, Vector3) {
        let [ox, oy, oz] = self.origin;
        let [ax, ay, az] = self.axis;
        let [rx, ry, rz] = self.reference;
        (
            Point3::new(ox, oy, oz),
            Vector3::new(ax, ay, az),
            Vector3::new(rx, ry, rz),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Circle {
    pub(crate) frame: Frame,
    pub(crate) radius: f64,
}

impl Circle {
    fn curve(self) -> CircleCurve {
        let (center, axis, reference) = self.frame.vectors();
        CircleCurve::try_new(center, axis, reference, self.radius).expect("circle")
    }
}

pub(crate) fn assert_range(
    quantity: Option<&crate::value::Quantity<crate::value::Range>>,
    [min, max]: [f64; 2],
    scale: f64,
) {
    let measured = quantity
        .and_then(crate::value::Quantity::measured)
        .expect("expected a measured range");
    let numeric = measured.numeric_error().get();
    for (computed, expected) in [
        (measured.value().min.get(), min),
        (measured.value().max.get(), max),
    ] {
        let allowed = numeric + TEST_ABSOLUTE_FLOOR * expected.abs().max(scale);
        assert!(
            (computed - expected).abs() <= allowed,
            "the measured value lies within its allowance of the expected value"
        );
    }
}

pub(crate) fn assert_tight_box(
    quantity: &crate::value::Quantity<crate::value::BoxValue>,
    min: [f64; 3],
    max: [f64; 3],
    scale: f64,
) {
    let measured = quantity.measured().expect("expected a measured box");
    assert_eq!(measured.value().kind, crate::value::BoxKind::Tight);
    let numeric = measured.numeric_error().get();
    let (low, high) = (measured.value().min.get(), measured.value().max.get());
    for (computed, expected) in [
        (low.x, min[0]),
        (low.y, min[1]),
        (low.z, min[2]),
        (high.x, max[0]),
        (high.y, max[1]),
        (high.z, max[2]),
    ] {
        let allowed = numeric + TEST_ABSOLUTE_FLOOR * expected.abs().max(scale);
        assert!(
            (computed - expected).abs() <= allowed,
            "the measured value lies within its allowance of the expected value"
        );
    }
}

pub(crate) struct Builder {
    ir: CadIr,
    next: usize,
    faces: Vec<FaceId>,
}

fn id<T>(mint: impl Fn(String) -> Result<T, cadmpeg_ir::IdentityError>, kind: &str, n: usize) -> T {
    mint(format!("test:model:{kind}#{n:04}")).expect("test identity grammar")
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self {
            ir: CadIr::empty(),
            next: 0,
            faces: Vec::new(),
        }
    }

    fn serial(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    pub(crate) fn vertex(&mut self, position: [f64; 3]) -> VertexId {
        let n = self.serial();
        let point = id(PointId::mint, "point", n);
        let vertex = id(VertexId::mint, "vertex", n);
        let [x, y, z] = position;
        self.ir.geometry.points.push(Point::new(
            point.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, z)).expect("finite"),
            None,
        ));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vertex.clone(), point));
        vertex
    }

    fn position(&self, vertex: &VertexId) -> Point3 {
        let point = self
            .ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| candidate.id == *vertex)
            .map(|vertex| vertex.point.clone())
            .expect("vertex exists");
        self.ir
            .geometry
            .points
            .iter()
            .find(|candidate| candidate.id == point)
            .map(|point| point.position().get())
            .expect("point exists")
    }

    fn curve(&mut self, geometry: SolvedCurveGeometry) -> CurveId {
        let n = self.serial();
        let curve = id(CurveId::mint, "curve", n);
        self.ir
            .geometry
            .curves
            .push(Curve::new(curve.clone(), CurveGeometry::Solved(geometry)));
        curve
    }

    fn edge(&mut self, carrier: EdgeCarrier, start: VertexId, end: VertexId) -> EdgeId {
        let n = self.serial();
        let edge = id(EdgeId::mint, "edge", n);
        self.ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            ..Edge::new(edge.clone(), carrier)
        });
        edge
    }

    pub(crate) fn line(&mut self, start: &VertexId, end: &VertexId) -> EdgeId {
        let a = self.position(start);
        let b = self.position(end);
        let direction = b.vector_from(a);
        let length = direction.norm();
        let curve = self.curve(SolvedCurveGeometry::Line(
            LineCurve::try_new(a, direction.scale(1.0 / length)).expect("line"),
        ));
        self.edge(
            EdgeCarrier::new(Some(curve), Some([0.0, length])).expect("carrier"),
            start.clone(),
            end.clone(),
        )
    }

    pub(crate) fn circle(
        &mut self,
        center: [f64; 3],
        axis: [f64; 3],
        reference: [f64; 3],
        radius: f64,
        vertex: &VertexId,
    ) -> EdgeId {
        let [cx, cy, cz] = center;
        let [ax, ay, az] = axis;
        let [rx, ry, rz] = reference;
        let curve = self.curve(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(cx, cy, cz),
                Vector3::new(ax, ay, az),
                Vector3::new(rx, ry, rz),
                radius,
            )
            .expect("circle"),
        ));
        self.edge(
            EdgeCarrier::unbounded(Some(curve)),
            vertex.clone(),
            vertex.clone(),
        )
    }

    pub(crate) fn arc(
        &mut self,
        circle: Circle,
        range: [f64; 2],
        start: &VertexId,
        end: &VertexId,
    ) -> EdgeId {
        let curve = self.curve(SolvedCurveGeometry::Circle(circle.curve()));
        self.edge(
            EdgeCarrier::new(Some(curve), Some(range)).expect("carrier"),
            start.clone(),
            end.clone(),
        )
    }

    pub(crate) fn ellipse_arc(
        &mut self,
        frame: Frame,
        [major, minor]: [f64; 2],
        range: [f64; 2],
        start: &VertexId,
        end: &VertexId,
    ) -> EdgeId {
        let (center, axis, reference) = frame.vectors();
        let curve = self.curve(SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(center, axis, reference, major, minor).expect("ellipse"),
        ));
        self.edge(
            EdgeCarrier::new(Some(curve), Some(range)).expect("carrier"),
            start.clone(),
            end.clone(),
        )
    }

    fn polyline_curve<'a>(&mut self, corners: impl IntoIterator<Item = &'a [f64; 3]>) -> CurveId {
        let points: Vec<_> = corners
            .into_iter()
            .map(|&[x, y, z]| Point3::new(x, y, z))
            .collect();
        let segments = points.len() - 1;
        self.curve(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                polyline_knots(segments),
                NurbsPoles3::from_lanes(points, None).expect("poles"),
                false,
            )
            .expect("polyline"),
        ))
    }

    pub(crate) fn closed_polyline(&mut self, corners: &[[f64; 3]], vertex: &VertexId) -> EdgeId {
        let curve = self.polyline_curve(corners.iter().chain(corners.first()));
        self.edge(
            EdgeCarrier::unbounded(Some(curve)),
            vertex.clone(),
            vertex.clone(),
        )
    }

    pub(crate) fn polyline(
        &mut self,
        corners: &[[f64; 3]],
        start: &VertexId,
        end: &VertexId,
    ) -> EdgeId {
        let curve = self.polyline_curve(corners);
        let segments = corners.len() - 1;
        let last = f64::from(u32::try_from(segments).expect("segment count"));
        self.edge(
            EdgeCarrier::new(Some(curve), Some([0.0, last])).expect("carrier"),
            start.clone(),
            end.clone(),
        )
    }

    pub(crate) fn open_polyline(
        &mut self,
        corners: &[[f64; 3]],
        start: &VertexId,
        end: &VertexId,
    ) -> EdgeId {
        let curve = self.polyline_curve(corners);
        self.edge(
            EdgeCarrier::unbounded(Some(curve)),
            start.clone(),
            end.clone(),
        )
    }

    pub(crate) fn closed_polyline_pcurve(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        corners: &[[f64; 2]],
        range: Option<[f64; 2]>,
    ) {
        let points = corners
            .iter()
            .chain(corners.first())
            .map(|&[u, v]| Point2::new(u, v))
            .collect();
        let nurbs = PcurveNurbs::new(
            1,
            polyline_knots(corners.len()),
            PcurveNurbsPoles::from_lanes(points, None).expect("poles"),
            false,
        )
        .expect("polyline pcurve");
        self.pcurve_use(face, at, PcurveGeometry::Nurbs { nurbs }, range);
    }

    pub(crate) fn open_polyline_pcurve(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        corners: &[[f64; 2]],
        range: Option<[f64; 2]>,
    ) {
        let points = corners.iter().map(|&[u, v]| Point2::new(u, v)).collect();
        let nurbs = PcurveNurbs::new(
            1,
            polyline_knots(corners.len() - 1),
            PcurveNurbsPoles::from_lanes(points, None).expect("poles"),
            false,
        )
        .expect("polyline pcurve");
        self.pcurve_use(face, at, PcurveGeometry::Nurbs { nurbs }, range);
    }

    pub(crate) fn degenerate_edge(&mut self, vertex: &VertexId) -> EdgeId {
        let point = self.position(vertex);
        let curve = self.curve(SolvedCurveGeometry::Degenerate(
            DegenerateCurve::try_new(point).expect("point"),
        ));
        self.edge(
            EdgeCarrier::unbounded(Some(curve)),
            vertex.clone(),
            vertex.clone(),
        )
    }

    pub(crate) fn degenerate_open_edge(&mut self, start: &VertexId, end: &VertexId) -> EdgeId {
        let point = self.position(start);
        let curve = self.curve(SolvedCurveGeometry::Degenerate(
            DegenerateCurve::try_new(point).expect("point"),
        ));
        self.edge(
            EdgeCarrier::unbounded(Some(curve)),
            start.clone(),
            end.clone(),
        )
    }

    pub(crate) fn bare_edge(&mut self, start: &VertexId, end: &VertexId) -> EdgeId {
        self.edge(EdgeCarrier::unbounded(None), start.clone(), end.clone())
    }

    pub(crate) fn line_pcurve(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        origin: [f64; 2],
        direction: [f64; 2],
        range: [f64; 2],
    ) {
        let geometry = PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(origin[0], origin[1]),
                Point2::new(direction[0], direction[1]),
            )
            .expect("line pcurve"),
        );
        self.pcurve_use(face, at, geometry, Some(range));
    }

    /// Append the counterclockwise circle pcurve of `radius` about `center`
    /// on the use interval `range` to the pcurve uses of the coedge at
    /// `position` of ring `ring` of `face`.
    pub(crate) fn circle_pcurve(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        center: [f64; 2],
        radius: f64,
        range: [f64; 2],
    ) {
        self.circle_pcurve_on_axes(face, at, center, [1.0, 0.0], radius, range);
    }

    /// [`Builder::circle_pcurve`] with the first axis `x_axis`, the second
    /// axis `(0, 1)`: `x_axis = (−1, 0)` makes the circle clockwise.
    pub(crate) fn circle_pcurve_on_axes(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        center: [f64; 2],
        x_axis: [f64; 2],
        radius: f64,
        range: [f64; 2],
    ) {
        let geometry = PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(center[0], center[1]),
                Point2::new(x_axis[0], x_axis[1]),
                Point2::new(0.0, 1.0),
                radius,
            )
            .expect("circle pcurve"),
        );
        self.pcurve_use(face, at, geometry, Some(range));
    }

    pub(crate) fn polar_harmonic_pcurve(
        &mut self,
        face: &FaceId,
        at: [usize; 2],
        axial: [f64; 3],
        range: [f64; 2],
    ) {
        let geometry = PcurveGeometry::PolarHarmonic(
            PolarHarmonicPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                axial[0],
                axial[1],
                axial[2],
            )
            .expect("polar harmonic pcurve"),
        );
        self.pcurve_use(face, at, geometry, Some(range));
    }

    fn pcurve_use(
        &mut self,
        face: &FaceId,
        [ring, position]: [usize; 2],
        geometry: PcurveGeometry,
        range: Option<[f64; 2]>,
    ) {
        let n = self.serial();
        let pcurve = id(PcurveId::mint, "pcurve", n);
        self.ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry,
            metadata: PcurveMetadata::default(),
        });
        let loop_id = self
            .ir
            .geometry
            .faces
            .iter()
            .find(|candidate| candidate.id == *face)
            .and_then(|face| face.loops.stated().nth(ring).cloned())
            .expect("face loop");
        let coedge_id = self
            .ir
            .geometry
            .loops
            .iter()
            .find(|candidate| candidate.id == loop_id)
            .and_then(|face_loop| face_loop.coedges().get(position).cloned())
            .expect("loop coedge");
        let coedge = self
            .ir
            .geometry
            .coedges
            .iter_mut()
            .find(|candidate| candidate.id == coedge_id)
            .expect("coedge");
        coedge.pcurves.push(PcurveUse {
            parameter_range: range.map(|range| DirectedParameterRange::new(range).expect("range")),
            ..PcurveUse::new(pcurve)
        });
    }

    pub(crate) fn set_last_pcurve_metadata(
        &mut self,
        parameter_range: Option<[f64; 2]>,
        fit_tolerance: Option<f64>,
    ) {
        let pcurve = self.ir.geometry.pcurves.last_mut().expect("last pcurve");
        pcurve.metadata = PcurveMetadata::General {
            form: cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::try_new(
                None,
                parameter_range,
                fit_tolerance,
            )
            .expect("pcurve metadata"),
        };
    }

    pub(crate) fn clear_last_pcurve_use_range(
        &mut self,
        face: &FaceId,
        [ring, position]: [usize; 2],
    ) {
        let loop_id = self
            .ir
            .geometry
            .faces
            .iter()
            .find(|candidate| candidate.id == *face)
            .and_then(|face| face.loops.stated().nth(ring).cloned())
            .expect("face loop");
        let coedge_id = self
            .ir
            .geometry
            .loops
            .iter()
            .find(|candidate| candidate.id == loop_id)
            .and_then(|face_loop| face_loop.coedges().get(position).cloned())
            .expect("loop coedge");
        let coedge = self
            .ir
            .geometry
            .coedges
            .iter_mut()
            .find(|candidate| candidate.id == coedge_id)
            .expect("coedge");
        coedge
            .pcurves
            .last_mut()
            .expect("last pcurve use")
            .parameter_range = None;
    }

    pub(crate) fn cylinder(&mut self, frame: Frame, radius: f64) -> SurfaceId {
        let (origin, axis, reference) = frame.vectors();
        self.surface(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, radius).expect("cylinder"),
        ))
    }

    pub(crate) fn cone(&mut self, frame: Frame, radius: f64, half_angle: f64) -> SurfaceId {
        let (origin, axis, reference) = frame.vectors();
        self.surface(SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, axis, reference, radius, 1.0, half_angle).expect("cone"),
        ))
    }

    pub(crate) fn sphere(&mut self, frame: Frame, radius: f64) -> SurfaceId {
        let (origin, axis, reference) = frame.vectors();
        self.surface(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, axis, reference, radius).expect("sphere"),
        ))
    }

    pub(crate) fn torus(&mut self, frame: Frame, major: f64, minor: f64) -> SurfaceId {
        let (origin, axis, reference) = frame.vectors();
        self.surface(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin, axis, reference, major, minor).expect("torus"),
        ))
    }

    pub(crate) fn degenerate_torus(
        &mut self,
        frame: Frame,
        major: f64,
        minor: f64,
        select_outer: bool,
    ) -> SurfaceId {
        let (origin, axis, reference) = frame.vectors();
        let n = self.serial();
        let surface = id(SurfaceId::mint, "surface", n);
        let construction = id(ProceduralSurfaceId::mint, "degenerate-torus", n);
        self.ir
            .geometry
            .procedural_surfaces
            .push(ProceduralSurface::new(
                construction.clone(),
                ProceduralSurfaceDefinition::DegenerateTorus { select_outer },
                None,
            ));
        self.ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Procedural {
                construction,
                cache: Some(SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(origin, axis, reference, major, minor).expect("torus"),
                )),
            },
        ));
        surface
    }

    pub(crate) fn vertex_face(
        &mut self,
        surface: &SurfaceId,
        sense: Sense,
        vertices: &[VertexId],
    ) -> FaceId {
        let face = self.face(surface, sense, &[], false);
        let mut loops = Vec::new();
        for vertex in vertices {
            let m = self.serial();
            let loop_id = id(LoopId::mint, "loop", m);
            self.ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Vertex {
                    vertex: vertex.clone(),
                    pcurves: Vec::new(),
                },
            });
            loops.push(loop_id);
        }
        let record = self
            .ir
            .geometry
            .faces
            .iter_mut()
            .find(|candidate| candidate.id == face)
            .expect("face");
        record.loops = FaceLoops::unspecified(loops);
        face
    }

    pub(crate) fn nurbs(
        &mut self,
        u: (u32, Vec<f64>),
        v: (u32, Vec<f64>),
        rows: &[Vec<([f64; 3], f64)>],
    ) -> SurfaceId {
        let point = |[x, y, z]: [f64; 3]| Point3::new(x, y, z);
        let rational = rows.iter().flatten().any(|(_, weight)| *weight != 1.0);
        let poles = if rational {
            NurbsPoleGrid::Rational {
                rows: rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|(pole, weight)| WeightedPole3 {
                                point: point(*pole),
                                weight: NonZeroReal::new(*weight).expect("weight"),
                            })
                            .collect()
                    })
                    .collect(),
            }
        } else {
            NurbsPoleGrid::Polynomial {
                rows: rows
                    .iter()
                    .map(|row| row.iter().map(|(pole, _)| point(*pole)).collect())
                    .collect(),
            }
        };
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(u.0, u.1, false),
            NurbsSurfaceAxis::new(v.0, v.1, false),
            poles,
            false,
        )
        .expect("NURBS surface");
        self.surface(SolvedSurfaceGeometry::Nurbs(surface))
    }

    pub(crate) fn plane(
        &mut self,
        origin: [f64; 3],
        normal: [f64; 3],
        u_axis: [f64; 3],
    ) -> SurfaceId {
        let [ox, oy, oz] = origin;
        let [nx, ny, nz] = normal;
        let [ux, uy, uz] = u_axis;
        self.surface(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(ox, oy, oz),
                Vector3::new(nx, ny, nz),
                Vector3::new(ux, uy, uz),
            )
            .expect("plane"),
        ))
    }

    pub(crate) fn surface(&mut self, geometry: SolvedSurfaceGeometry) -> SurfaceId {
        let n = self.serial();
        let surface = id(SurfaceId::mint, "surface", n);
        self.ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(geometry),
        ));
        surface
    }

    pub(crate) fn face(
        &mut self,
        surface: &SurfaceId,
        sense: Sense,
        rings: &[Vec<(EdgeId, Sense)>],
        classified: bool,
    ) -> FaceId {
        let n = self.serial();
        let face = id(FaceId::mint, "face", n);
        let mut loops = Vec::new();
        for ring in rings {
            let m = self.serial();
            let loop_id = id(LoopId::mint, "loop", m);
            let mut coedges = Vec::new();
            for (edge, coedge_sense) in ring {
                let k = self.serial();
                let coedge = id(CoedgeId::mint, "coedge", k);
                self.ir.geometry.coedges.push(Coedge::new(
                    coedge.clone(),
                    loop_id.clone(),
                    edge.clone(),
                    coedge.clone(),
                    *coedge_sense,
                ));
                coedges.push(coedge);
            }
            self.ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
            });
            loops.push(loop_id);
        }
        let loops = if classified {
            let mut iter = loops.into_iter();
            let outer = iter.next().expect("an outer loop");
            FaceLoops::classified(outer, iter.collect())
        } else {
            FaceLoops::unspecified(loops)
        };
        self.ir.geometry.faces.push(Face::new(
            face.clone(),
            id(ShellId::mint, "shell", 0),
            surface.clone(),
            sense,
            loops,
        ));
        self.faces.push(face.clone());
        face
    }

    pub(crate) fn reverse_listing(&mut self, face: &FaceId, index: usize) {
        let loop_id = self
            .ir
            .geometry
            .faces
            .iter()
            .find(|candidate| candidate.id == *face)
            .and_then(|face| face.loops.stated().nth(index).cloned())
            .expect("face loop");
        let face_loop = self
            .ir
            .geometry
            .loops
            .iter_mut()
            .find(|candidate| candidate.id == loop_id)
            .expect("loop");
        let mut coedges = face_loop.coedges().to_vec();
        coedges.reverse();
        face_loop.replace_ring(coedges, Vec::new()).expect("ring");
    }

    pub(crate) fn finish(mut self, kind: BodyKind) -> CadIr {
        let shell = id(ShellId::mint, "shell", 0);
        let region = id(RegionId::mint, "region", 0);
        let body = id(BodyId::mint, "body", 0);
        let wire_edges = if self.faces.is_empty() {
            self.ir
                .geometry
                .edges
                .iter()
                .map(|edge| edge.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        self.ir.geometry.shells.push(Shell::with_members(
            shell.clone(),
            region.clone(),
            wire_edges,
            Vec::new(),
        ));
        self.ir
            .geometry
            .regions
            .push(Region::new(region.clone(), body.clone(), vec![shell]));
        self.ir.geometry.bodies.push(Body::new(body, kind));
        let coedges = self.ir.geometry.coedges.clone();
        for coedge in &mut self.ir.geometry.coedges {
            let partners: Vec<&Coedge> = coedges
                .iter()
                .filter(|other| other.edge == coedge.edge)
                .collect();
            let position = partners
                .iter()
                .position(|other| other.id == coedge.id)
                .expect("coedge is its own partner");
            coedge.radial_next = partners[(position + 1) % partners.len()].id.clone();
        }
        self.ir.finalize();
        self.ir
    }
}

fn polyline_knots(corners: usize) -> Vec<f64> {
    let last = u32::try_from(corners).expect("corner count");
    std::iter::once(0.0)
        .chain((0..=last).map(f64::from))
        .chain(std::iter::once(f64::from(last)))
        .collect()
}

type BoxFace = ([f64; 3], [f64; 3], [f64; 3], [(usize, bool); 4]);

/// The solid box from `min` to `max`: eight corners, twelve line edges and
/// six plane faces whose carriers face outward and whose rings run
/// counterclockwise about the outward normal.
pub(crate) fn cuboid(min: [f64; 3], max: [f64; 3]) -> CadIr {
    placed_cuboid(min, max, |point| point, |direction| direction)
}

pub(crate) fn rotation(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let length = axis.iter().map(|c| c * c).sum::<f64>().sqrt();
    let [x, y, z] = axis.map(|c| c / length);
    let (sin, cos) = angle.sin_cos();
    let rest = 1.0 - cos;
    [
        [
            cos + x * x * rest,
            x * y * rest - z * sin,
            x * z * rest + y * sin,
        ],
        [
            y * x * rest + z * sin,
            cos + y * y * rest,
            y * z * rest - x * sin,
        ],
        [
            z * x * rest - y * sin,
            z * y * rest + x * sin,
            cos + z * z * rest,
        ],
    ]
}

fn rotate(rows: &[[f64; 3]; 3], vector: [f64; 3]) -> [f64; 3] {
    rows.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
}

pub(crate) fn rotated_cuboid(
    rows: &[[f64; 3]; 3],
    offset: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
) -> CadIr {
    placed_cuboid(
        min,
        max,
        |point| {
            let turned = rotate(rows, point);
            std::array::from_fn(|axis| turned[axis] + offset[axis])
        },
        |direction| rotate(rows, direction),
    )
}

fn placed_cuboid(
    min: [f64; 3],
    max: [f64; 3],
    place: impl Fn([f64; 3]) -> [f64; 3],
    turn: impl Fn([f64; 3]) -> [f64; 3],
) -> CadIr {
    let mut builder = Builder::new();
    add_cuboid(
        &mut builder,
        &mut Shared::default(),
        (min, max),
        &[],
        place,
        turn,
    );
    builder.finish(BodyKind::Solid)
}

/// The vertices and line edges boxes in one shell share, by position.
#[derive(Default)]
struct Shared {
    vertices: Vec<([u64; 3], VertexId)>,
    edges: Vec<((VertexId, VertexId), EdgeId)>,
}

impl Shared {
    fn vertex(&mut self, builder: &mut Builder, position: [f64; 3]) -> VertexId {
        let key = position.map(f64::to_bits);
        if let Some((_, vertex)) = self.vertices.iter().find(|(known, _)| *known == key) {
            return vertex.clone();
        }
        let vertex = builder.vertex(position);
        self.vertices.push((key, vertex.clone()));
        vertex
    }

    fn line(&mut self, builder: &mut Builder, start: &VertexId, end: &VertexId) -> EdgeId {
        let key = (start.clone(), end.clone());
        if let Some((_, edge)) = self.edges.iter().find(|(known, _)| *known == key) {
            return edge.clone();
        }
        let edge = builder.line(start, end);
        self.edges.push((key, edge.clone()));
        edge
    }
}

/// The boxes `[0, 1]² × [0, 1]` and `[1, 2]² × [0, 1]` in one shell. They
/// touch along the line `x = y = 1`, one edge that four faces use.
pub(crate) fn cuboids_sharing_an_edge() -> CadIr {
    cuboids_in_one_shell(&[([0.0; 3], [1.0; 3]), ([1.0, 1.0, 0.0], [2.0, 2.0, 1.0])])
}

/// The boxes from `min` to `max` in one shell; equal corners share a vertex
/// and equal lines an edge. Each face has its own surface.
pub(crate) fn cuboids_in_one_shell(boxes: &[([f64; 3], [f64; 3])]) -> CadIr {
    let mut builder = Builder::new();
    let mut shared = Shared::default();
    for &corners in boxes {
        add_cuboid(
            &mut builder,
            &mut shared,
            corners,
            &[],
            |point| point,
            |direction| direction,
        );
    }
    builder.finish(BodyKind::Solid)
}

/// The unit box stated twice in one shell. The second statement splits three
/// edges in their middle, so that no two faces have the same boundary.
pub(crate) fn cuboid_stated_twice_with_split_edges() -> CadIr {
    let mut builder = Builder::new();
    let mut shared = Shared::default();
    // Bottom and front, right and top, back and left.
    for split in [&[][..], &[0, 5, 11]] {
        add_cuboid(
            &mut builder,
            &mut shared,
            ([0.0; 3], [1.0; 3]),
            split,
            |point| point,
            |direction| direction,
        );
    }
    builder.finish(BodyKind::Solid)
}

/// Adds the box between two corners. Each edge in `split` is two lines.
fn add_cuboid(
    builder: &mut Builder,
    shared: &mut Shared,
    (min, max): ([f64; 3], [f64; 3]),
    split: &[usize],
    place: impl Fn([f64; 3]) -> [f64; 3],
    turn: impl Fn([f64; 3]) -> [f64; 3],
) {
    let corners: Vec<VertexId> = (0..8)
        .map(|index: usize| {
            let x = if matches!(index % 4, 1 | 2) {
                max[0]
            } else {
                min[0]
            };
            let y = if matches!(index % 4, 2 | 3) {
                max[1]
            } else {
                min[1]
            };
            let z = if index < 4 { min[2] } else { max[2] };
            shared.vertex(builder, place([x, y, z]))
        })
        .collect();
    let edges: Vec<Vec<EdgeId>> = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ]
    .iter()
    .enumerate()
    .map(|(index, (start, end))| {
        let (start, end) = (&corners[*start], &corners[*end]);
        if !split.contains(&index) {
            return vec![shared.line(builder, start, end)];
        }
        let (a, b) = (builder.position(start), builder.position(end));
        let middle = [0.5 * (a.x + b.x), 0.5 * (a.y + b.y), 0.5 * (a.z + b.z)];
        let middle = shared.vertex(builder, middle);
        vec![
            shared.line(builder, start, &middle),
            shared.line(builder, &middle, end),
        ]
    })
    .collect();
    let x_axis = [1.0, 0.0, 0.0];
    let faces: [BoxFace; 6] = [
        (
            [0.0, 0.0, -1.0],
            min,
            x_axis,
            [(0, false), (3, false), (2, false), (1, false)],
        ),
        (
            [0.0, 0.0, 1.0],
            [min[0], min[1], max[2]],
            x_axis,
            [(7, true), (4, true), (5, true), (6, true)],
        ),
        (
            [0.0, -1.0, 0.0],
            min,
            x_axis,
            [(0, true), (9, true), (4, false), (8, false)],
        ),
        (
            [1.0, 0.0, 0.0],
            [max[0], min[1], min[2]],
            [0.0, 1.0, 0.0],
            [(1, true), (10, true), (5, false), (9, false)],
        ),
        (
            [0.0, 1.0, 0.0],
            [min[0], max[1], min[2]],
            x_axis,
            [(2, true), (11, true), (6, false), (10, false)],
        ),
        (
            [-1.0, 0.0, 0.0],
            min,
            [0.0, 1.0, 0.0],
            [(3, true), (8, true), (7, false), (11, false)],
        ),
    ];
    for (normal, origin, u_axis, ring) in faces {
        let surface = builder.plane(place(origin), turn(normal), turn(u_axis));
        let ring: Vec<(EdgeId, Sense)> = ring
            .iter()
            .flat_map(|(edge, forward)| {
                let mut lines = edges[*edge].clone();
                let sense = if *forward {
                    Sense::Forward
                } else {
                    lines.reverse();
                    Sense::Reversed
                };
                lines.into_iter().map(move |line| (line, sense))
            })
            .collect();
        builder.face(&surface, Sense::Forward, &[ring], true);
    }
}

/// The prisms over counterclockwise polygons, from `z = 0` to `z = 1`, in one
/// shell; equal corners share a vertex and equal lines an edge. The planes of
/// the faces with sense `Reversed` point into the material.
pub(crate) fn prisms_in_one_shell(polygons: &[&[[f64; 2]]], sense: Sense) -> CadIr {
    let mut builder = Builder::new();
    let mut shared = Shared::default();
    let outward = |[x, y, z]: [f64; 3]| match sense {
        Sense::Forward => [x, y, z],
        Sense::Reversed => [-x, -y, -z],
    };
    for polygon in polygons {
        let next = |index: usize| (index + 1) % polygon.len();
        let mut at = |builder: &mut Builder, z: f64| -> Vec<VertexId> {
            polygon
                .iter()
                .map(|[x, y]| shared.vertex(builder, [*x, *y, z]))
                .collect()
        };
        let low = at(&mut builder, 0.0);
        let high = at(&mut builder, 1.0);
        let mut lines =
            |builder: &mut Builder, from: &[VertexId], to: &dyn Fn(usize) -> VertexId| {
                from.iter()
                    .enumerate()
                    .map(|(index, start)| shared.line(builder, start, &to(index)))
                    .collect::<Vec<EdgeId>>()
            };
        let low_edges = lines(&mut builder, &low, &|index| low[next(index)].clone());
        let high_edges = lines(&mut builder, &high, &|index| high[next(index)].clone());
        let upright = lines(&mut builder, &low, &|index| high[index].clone());
        let x_axis = [1.0, 0.0, 0.0];
        let floor = builder.plane([0.0; 3], outward([0.0, 0.0, -1.0]), x_axis);
        let ring = low_edges
            .iter()
            .rev()
            .map(|edge| (edge.clone(), Sense::Reversed))
            .collect();
        builder.face(&floor, sense, &[ring], true);
        let roof = builder.plane([0.0, 0.0, 1.0], outward([0.0, 0.0, 1.0]), x_axis);
        let ring = high_edges
            .iter()
            .map(|edge| (edge.clone(), Sense::Forward))
            .collect();
        builder.face(&roof, sense, &[ring], true);
        for (index, &[x, y]) in polygon.iter().enumerate() {
            let [to_x, to_y] = polygon[next(index)];
            let length = (to_x - x).hypot(to_y - y);
            let along = [(to_x - x) / length, (to_y - y) / length, 0.0];
            let side = builder.plane([x, y, 0.0], outward([along[1], -along[0], 0.0]), along);
            let ring = vec![
                (low_edges[index].clone(), Sense::Forward),
                (upright[next(index)].clone(), Sense::Forward),
                (high_edges[index].clone(), Sense::Reversed),
                (upright[index].clone(), Sense::Reversed),
            ];
            builder.face(&side, sense, &[ring], true);
        }
    }
    builder.finish(BodyKind::Solid)
}

/// Four faces that use one edge, two on the cylinder `x² + y² = 1` and two on
/// the cylinder `x² + z² = 1`. The edge lies on the ellipse
/// `(sin t, cos t, cos t)` over `range`. At `t = π/2` the cylinders are
/// tangent, and their order around the ellipse changes.
pub(crate) fn cylinders_crossing_at_an_ellipse(range: [f64; 2]) -> CadIr {
    let mut builder = Builder::new();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let [start, end] = range.map(|t: f64| {
        let (sine, cosine) = t.sin_cos();
        builder.vertex([sine, cosine, cosine])
    });
    let edge = builder.ellipse_arc(
        Frame {
            origin: [0.0; 3],
            axis: [0.0, half, -half],
            reference: [0.0, half, half],
        },
        [std::f64::consts::SQRT_2, 1.0],
        range,
        &start,
        &end,
    );
    let upright = builder.cylinder(Frame::z_up([0.0; 3]), 1.0);
    let lying = builder.cylinder(
        Frame {
            origin: [0.0; 3],
            axis: [0.0, 1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
        },
        1.0,
    );
    for (surface, coedge) in [(&upright, Sense::Forward), (&lying, Sense::Reversed)] {
        for sense in [Sense::Forward, Sense::Reversed] {
            builder.face(surface, sense, &[vec![(edge.clone(), coedge)]], false);
        }
    }
    builder.finish(BodyKind::Solid)
}

/// The disk of radius 1 from `z = 0` to `z = 1`, and the ring from radius 1 to
/// radius 2 from `z = 1` to `z = 2`, in one shell. They touch along the circle
/// of radius 1 at `z = 1`, one edge that four faces use.
pub(crate) fn disk_and_ring_sharing_a_circle() -> CadIr {
    let mut builder = Builder::new();
    let z_axis = [0.0, 0.0, 1.0];
    let x_axis = [1.0, 0.0, 0.0];
    let circle = |builder: &mut Builder, radius: f64, z: f64| {
        let vertex = builder.vertex([radius, 0.0, z]);
        let edge = builder.circle([0.0, 0.0, z], z_axis, x_axis, radius, &vertex);
        (vertex, edge)
    };
    let foot = circle(&mut builder, 1.0, 0.0);
    let shared = circle(&mut builder, 1.0, 1.0);
    let bore = circle(&mut builder, 1.0, 2.0);
    let rim_low = circle(&mut builder, 2.0, 1.0);
    let rim_high = circle(&mut builder, 2.0, 2.0);
    for (low, high, radius, sense) in [
        (&foot, &shared, 1.0, Sense::Forward),
        (&shared, &bore, 1.0, Sense::Reversed),
        (&rim_low, &rim_high, 2.0, Sense::Forward),
    ] {
        let side = builder.cylinder(Frame::z_up([0.0; 3]), radius);
        let seam = builder.line(&low.0, &high.0);
        let mut ring = vec![
            (low.1.clone(), Sense::Forward),
            (seam.clone(), Sense::Forward),
            (high.1.clone(), Sense::Reversed),
            (seam, Sense::Reversed),
        ];
        if sense == Sense::Reversed {
            ring.reverse();
            for (_, sense) in &mut ring {
                *sense = opposite(*sense);
            }
        }
        builder.face(&side, sense, &[ring], true);
    }
    for (z, sense, outer, inner) in [
        (0.0, Sense::Reversed, &foot, None),
        (1.0, Sense::Forward, &shared, None),
        (1.0, Sense::Reversed, &rim_low, Some(&shared)),
        (2.0, Sense::Forward, &rim_high, Some(&bore)),
    ] {
        let plane = builder.plane([0.0, 0.0, z], z_axis, x_axis);
        let mut rings = vec![vec![(outer.1.clone(), sense)]];
        rings.extend(inner.map(|inner| vec![(inner.1.clone(), opposite(sense))]));
        builder.face(&plane, sense, &rings, true);
    }
    builder.finish(BodyKind::Solid)
}

const fn opposite(sense: Sense) -> Sense {
    match sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}

pub(crate) fn prism(sides: usize) -> CadIr {
    let mut builder = Builder::new();
    let step = std::f64::consts::TAU / f64::from(u32::try_from(sides).expect("side count"));
    let corner = |index: usize, z: f64| {
        let angle = step * f64::from(u32::try_from(index % sides).expect("corner"));
        [angle.cos(), angle.sin(), z]
    };
    let bottom: Vec<VertexId> = (0..sides)
        .map(|index| builder.vertex(corner(index, 0.0)))
        .collect();
    let top: Vec<VertexId> = (0..sides)
        .map(|index| builder.vertex(corner(index, 1.0)))
        .collect();
    let next = |index: usize| (index + 1) % sides;
    let bottom_edges: Vec<EdgeId> = (0..sides)
        .map(|index| builder.line(&bottom[index], &bottom[next(index)]))
        .collect();
    let top_edges: Vec<EdgeId> = (0..sides)
        .map(|index| builder.line(&top[index], &top[next(index)]))
        .collect();
    let vertical: Vec<EdgeId> = (0..sides)
        .map(|index| builder.line(&bottom[index], &top[index]))
        .collect();
    let x_axis = [1.0, 0.0, 0.0];
    let surface = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], x_axis);
    let ring: Vec<(EdgeId, Sense)> = std::iter::once(0)
        .chain((1..sides).rev())
        .map(|index| (bottom_edges[index].clone(), Sense::Reversed))
        .collect();
    builder.face(&surface, Sense::Forward, &[ring], true);
    let surface = builder.plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], x_axis);
    let ring: Vec<(EdgeId, Sense)> = top_edges
        .iter()
        .map(|edge| (edge.clone(), Sense::Forward))
        .collect();
    builder.face(&surface, Sense::Forward, &[ring], true);
    for index in 0..sides {
        let mid = step * (f64::from(u32::try_from(index).expect("side")) + 0.5);
        let (sin, cos) = mid.sin_cos();
        let surface = builder.plane(corner(index, 0.0), [cos, sin, 0.0], [-sin, cos, 0.0]);
        let ring = vec![
            (bottom_edges[index].clone(), Sense::Forward),
            (vertical[next(index)].clone(), Sense::Forward),
            (top_edges[index].clone(), Sense::Reversed),
            (vertical[index].clone(), Sense::Reversed),
        ];
        builder.face(&surface, Sense::Forward, &[ring], true);
    }
    builder.finish(BodyKind::Solid)
}

pub(crate) fn cylinder_solid(radius: f64, height: f64) -> CadIr {
    let mut builder = Builder::new();
    let low = builder.vertex([radius, 0.0, 0.0]);
    let high = builder.vertex([radius, 0.0, height]);
    let bottom = builder.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius, &low);
    let top = builder.circle(
        [0.0, 0.0, height],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
        &high,
    );
    let seam = builder.line(&low, &high);
    let side = builder.cylinder(Frame::z_up([0.0; 3]), radius);
    builder.face(
        &side,
        Sense::Forward,
        &[vec![
            (bottom.clone(), Sense::Forward),
            (seam.clone(), Sense::Forward),
            (top.clone(), Sense::Reversed),
            (seam, Sense::Reversed),
        ]],
        true,
    );
    let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &floor,
        Sense::Reversed,
        &[vec![(bottom, Sense::Reversed)]],
        true,
    );
    let roof = builder.plane([0.0, 0.0, height], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(&roof, Sense::Forward, &[vec![(top, Sense::Forward)]], true);
    builder.finish(BodyKind::Solid)
}

/// The plate of #188 case 3: the square `[0, 40]²` at `z = 0` with a hole of
/// diameter 20 centred at `(20, 20)`.
pub(crate) fn plate_with_hole(classified: bool) -> CadIr {
    let mut builder = Builder::new();
    let corners = [
        builder.vertex([0.0, 0.0, 0.0]),
        builder.vertex([40.0, 0.0, 0.0]),
        builder.vertex([40.0, 40.0, 0.0]),
        builder.vertex([0.0, 40.0, 0.0]),
    ];
    let sides: Vec<(EdgeId, Sense)> = (0..4)
        .map(|index| {
            (
                builder.line(&corners[index], &corners[(index + 1) % 4]),
                Sense::Forward,
            )
        })
        .collect();
    let seam = builder.vertex([30.0, 20.0, 0.0]);
    let hole = builder.circle(
        [20.0, 20.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        10.0,
        &seam,
    );
    let surface = builder.plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[sides, vec![(hole, Sense::Reversed)]],
        classified,
    );
    builder.finish(BodyKind::Sheet)
}

/// The unit square at `z = 0`, bounded counterclockwise by four line edges
/// with line pcurves. The first coedge's two pcurve uses split its side at
/// the midpoint. When `listed_backward`, they form their chain from the
/// coedge's end to its start: the end half first, each on a decreasing
/// range. Returns the document, that coedge and the face.
pub(crate) fn square_with_split_side(listed_backward: bool) -> (CadIr, CoedgeId, FaceId) {
    let mut builder = Builder::new();
    let corners = [
        builder.vertex([0.0, 0.0, 0.0]),
        builder.vertex([1.0, 0.0, 0.0]),
        builder.vertex([1.0, 1.0, 0.0]),
        builder.vertex([0.0, 1.0, 0.0]),
    ];
    let sides: Vec<(EdgeId, Sense)> = (0..4)
        .map(|index| {
            (
                builder.line(&corners[index], &corners[(index + 1) % 4]),
                Sense::Forward,
            )
        })
        .collect();
    let surface = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let face = builder.face(&surface, Sense::Forward, &[sides], true);
    let halves = if listed_backward {
        [[1.0, 0.5], [0.5, 0.0]]
    } else {
        [[0.0, 0.5], [0.5, 1.0]]
    };
    for range in halves {
        builder.line_pcurve(&face, [0, 0], [0.0, 0.0], [1.0, 0.0], range);
    }
    let rest = [
        ([1.0, 0.0], [0.0, 1.0]),
        ([1.0, 1.0], [-1.0, 0.0]),
        ([0.0, 1.0], [0.0, -1.0]),
    ];
    for (position, (origin, direction)) in rest.into_iter().enumerate() {
        builder.line_pcurve(&face, [0, position + 1], origin, direction, [0.0, 1.0]);
    }
    let ir = builder.finish(BodyKind::Sheet);
    let split = ir
        .geometry
        .loops
        .iter()
        .find(|face_loop| face_loop.face == face)
        .and_then(|face_loop| face_loop.coedges().first().cloned())
        .expect("the face's first coedge");
    (ir, split, face)
}

pub(crate) fn renamed(ir: &CadIr, from: &str, to: &str) -> CadIr {
    let text = ir.to_canonical_json().expect("json").replace(from, to);
    let mut copy = CadIr::from_json(&text).expect("renamed document");
    copy.finalize();
    copy
}

fn joined(earlier: &mut serde_json::Value, later: &serde_json::Value, arena: &str) {
    let (Some(fields), Some(others)) = (earlier.as_object_mut(), later.as_object()) else {
        panic!("`{arena}` states a record that is no object");
    };
    for (name, other) in others {
        match (fields.get_mut(name), other) {
            (Some(serde_json::Value::Array(members)), serde_json::Value::Array(more)) => {
                for member in more {
                    if !members.contains(member) {
                        members.push(member.clone());
                    }
                }
            }
            (Some(value), other) => assert_eq!(
                value, other,
                "`{arena}` states `{name}` differently for one id in the two documents"
            ),
            (None, other) => {
                fields.insert(name.clone(), other.clone());
            }
        }
    }
}

pub(crate) fn merged(a: &CadIr, b: &CadIr) -> CadIr {
    let mut first: serde_json::Value =
        serde_json::from_str(&a.to_canonical_json().expect("json")).expect("value");
    let second: serde_json::Value =
        serde_json::from_str(&b.to_canonical_json().expect("json")).expect("value");
    for home in cadmpeg_ir::ArenaHome::ALL {
        let (Some(arenas), Some(other)) = (
            first[home.as_str()].as_object_mut(),
            second[home.as_str()].as_object(),
        ) else {
            panic!("documents have every neutral home");
        };
        for (arena, records) in other {
            if let (Some(target), Some(records)) = (
                arenas
                    .get_mut(arena)
                    .and_then(serde_json::Value::as_array_mut),
                records.as_array(),
            ) {
                target.extend(records.iter().cloned());
                target.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
                target.dedup_by(|later, earlier| {
                    let repeated = later["id"] == earlier["id"];
                    if repeated {
                        joined(earlier, later, arena);
                    }
                    repeated
                });
            }
        }
    }
    let mut document = CadIr::from_json(&first.to_string()).expect("merged document");
    document.finalize();
    document
}
