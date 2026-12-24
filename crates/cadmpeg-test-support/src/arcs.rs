// SPDX-License-Identifier: Apache-2.0
//! A circular arc whose edge states no parameter range, as a wire and as the
//! boundary of a planar face.

use crate::model::{id, push_edge, push_vertex};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, PlacedCurve, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, ProceduralCurveId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Region, Sense, Shell,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};
use std::f64::consts::TAU;

/// Radius of the circle of an [`Arc`] in millimeters.
pub const ARC_RADIUS: f64 = 10.0;

/// The sweeps in radians that a writer keeps: 90, 120, 180 and 270 degrees,
/// and 3.2 radians. 120 degrees of a circle has an end whose angle is past the
/// stored sweep by one rounding step.
pub const ARC_SWEEPS: [f64; 5] = [
    std::f64::consts::FRAC_PI_2,
    std::f64::consts::TAU / 3.0,
    std::f64::consts::PI,
    1.5 * std::f64::consts::PI,
    3.2,
];

/// The angle in radians on the source circle at which the trim of
/// [`ArcCurve::Trimmed`] starts.
const TRIM_START: f64 = 1.0;

/// How a model states the curve of an [`Arc`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArcCurve {
    /// The part of a circle that a trim keeps.
    Trimmed,
    /// A whole circle under a placement.
    Placed,
    /// A whole circle. The edge states its range.
    Ranged,
    /// The whole circle as a periodic spline whose seam is the middle of the
    /// arc.
    Seam,
    /// An ellipse under a placement that makes it the circle.
    Squeezed,
}

/// A circular arc about the origin of the plane `z = 0`, from the angle 0
/// counterclockwise to the angle `sweep`.
#[derive(Debug, Clone, Copy)]
pub struct Arc {
    /// The angle in radians that the arc spans.
    pub sweep: f64,
    /// The form of the curve.
    pub curve: ArcCurve,
    /// Whether the curve runs clockwise.
    pub clockwise: bool,
    /// Whether the edge runs against its curve.
    pub against: bool,
    /// Distance in millimeters by which the vertex at the angle `sweep` lies
    /// outside the circle.
    pub off: f64,
}

impl Arc {
    /// Each arc of [`ARC_SWEEPS`] on a trimmed circle, in each direction of the
    /// curve and of the edge on it, and on a placed circle, on a spline that
    /// closes in the arc and on a squeezed ellipse in each direction.
    pub fn all() -> impl Iterator<Item = Self> {
        ARC_SWEEPS.into_iter().flat_map(|sweep| {
            [
                (ArcCurve::Trimmed, false, false),
                (ArcCurve::Trimmed, true, false),
                (ArcCurve::Trimmed, false, true),
                (ArcCurve::Trimmed, true, true),
                (ArcCurve::Placed, false, false),
                (ArcCurve::Placed, true, false),
                (ArcCurve::Seam, false, false),
                (ArcCurve::Seam, true, false),
                (ArcCurve::Squeezed, false, false),
                (ArcCurve::Squeezed, true, false),
            ]
            .map(|(curve, clockwise, against)| Self {
                sweep,
                curve,
                clockwise,
                against,
                off: 0.0,
            })
        })
    }

    /// The point of the arc at `fraction` of its sweep.
    #[must_use]
    pub fn at(&self, fraction: f64) -> Point3 {
        let angle = fraction * self.sweep;
        Point3::new(ARC_RADIUS * angle.cos(), ARC_RADIUS * angle.sin(), 0.0)
    }

    /// The same arc on a circle that it runs along, with its range stated.
    #[must_use]
    pub fn ranged(&self) -> Self {
        Self {
            curve: ArcCurve::Ranged,
            clockwise: false,
            against: false,
            ..*self
        }
    }

    /// A wire body whose one edge is the arc.
    #[must_use]
    pub fn wire(&self) -> CadIr {
        let mut ir = self.model();
        let edge = id(EdgeId::mint, "edge", "arc");
        push_body(&mut ir, BodyKind::Wire, |shell, region| {
            Shell::with_wire_edge(shell, region, edge)
        });
        ir.finalize();
        ir
    }

    /// A sheet body whose one face lies between the arc and its chord. The edge
    /// of the chord states its range.
    #[must_use]
    pub fn segment(&self) -> CadIr {
        let mut ir = self.model();
        let (start, end) = (self.at(0.0), self.at(1.0));
        let chord = start.vector_from(end);
        let length = chord.norm();
        push_edge(
            &mut ir,
            "chord",
            SolvedCurveGeometry::Line(
                LineCurve::try_new(end, chord.scale(1.0 / length)).expect("a line"),
            ),
            [0.0, length],
            ["end", "start"],
        );
        let along_arc = if self.runs_clockwise() {
            Sense::Reversed
        } else {
            Sense::Forward
        };
        let ring = [("arc", along_arc), ("chord", Sense::Forward)].map(|(key, sense)| {
            let coedge = id(CoedgeId::mint, "coedge", key);
            ir.geometry.coedges.push(Coedge {
                id: CoedgeId::clone(&coedge),
                owner_loop: id(LoopId::mint, "loop", "segment"),
                edge: id(EdgeId::mint, "edge", key),
                radial_next: CoedgeId::clone(&coedge),
                sense,
                pcurves: Vec::new(),
                use_curve: None,
            });
            coedge
        });
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", "segment"),
            face: id(FaceId::mint, "face", "segment"),
            boundary: LoopBoundary::Ring(LoopRing::new(ring.to_vec(), Vec::new()).expect("a ring")),
        });
        ir.geometry.surfaces.push(Surface {
            id: id(SurfaceId::mint, "surface", "segment"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin(), up(), along_x()).expect("a plane"),
            )),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: id(FaceId::mint, "face", "segment"),
            shell: id(ShellId::mint, "shell", "arc"),
            surface: id(SurfaceId::mint, "surface", "segment"),
            sense: Sense::Forward,
            loops: FaceLoops::classified(id(LoopId::mint, "loop", "segment"), Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        push_body(&mut ir, BodyKind::Sheet, Shell::new);
        ir.finalize();
        ir
    }

    /// `-1.0` for a curve that runs clockwise, else `1.0`.
    fn turn(&self) -> f64 {
        if self.clockwise {
            -1.0
        } else {
            1.0
        }
    }

    /// The axis that the curve runs counterclockwise about.
    fn axis(&self) -> Vector3 {
        up().scale(self.turn())
    }

    /// Whether the edge runs clockwise.
    fn runs_clockwise(&self) -> bool {
        self.clockwise != self.against
    }

    /// The vertices, the curve and the edge of the arc.
    fn model(&self) -> CadIr {
        let mut ir = CadIr::empty();
        let end = self.at(1.0);
        let out = 1.0 + self.off / ARC_RADIUS;
        push_vertex(&mut ir, "start", self.at(0.0));
        push_vertex(&mut ir, "end", Point3::new(end.x * out, end.y * out, end.z));
        let curve: CurveId = id(CurveId::mint, "curve", "arc");
        let mut range = None;
        match self.curve {
            ArcCurve::Ranged => {
                push_curve(&mut ir, curve.clone(), circle(up()), None);
                range = Some([0.0, self.sweep]);
            }
            ArcCurve::Trimmed => {
                let source =
                    circle_from(up(), Vector3::new(TRIM_START.cos(), -TRIM_START.sin(), 0.0));
                let source_id: CurveId = id(CurveId::mint, "curve", "source");
                let subset = SubsetCurveConstruction::try_new(
                    source_id.clone(),
                    [TRIM_START, TRIM_START + self.sweep],
                    !self.clockwise,
                    None,
                )
                .expect("a part of the circle");
                let cache = subset.local_cache(&source).expect("a local cache");
                push_curve(&mut ir, source_id, source, Some(support()));
                push_curve(&mut ir, curve.clone(), cache, None);
                ir.geometry
                    .add_procedural_curve(
                        &curve,
                        ProceduralCurve::new(
                            id(ProceduralCurveId::mint, "construction", "arc"),
                            ProceduralCurveDefinition::Subset(subset),
                        ),
                    )
                    .expect("the trim defines the curve");
            }
            ArcCurve::Placed => {
                let placed = placed(circle(self.axis()), Transform::identity());
                push_curve(&mut ir, curve.clone(), placed, None);
            }
            ArcCurve::Seam => {
                let seam = 0.5 * self.turn() * self.sweep;
                let turn = circle(self.axis())
                    .to_nurbs([seam, seam + TAU], 8)
                    .expect("one turn of the circle");
                let points = turn.control_points();
                let weights = turn
                    .weights()
                    .map(|weights| weights.iter().map(|weight| weight.get()).collect());
                let periodic = NurbsCurve::from_lanes(
                    turn.degree(),
                    turn.knots().as_slice().to_vec(),
                    points.iter().map(|point| point.get()).collect(),
                    weights,
                    true,
                )
                .expect("a spline that closes");
                push_curve(
                    &mut ir,
                    curve.clone(),
                    SolvedCurveGeometry::Nurbs(periodic),
                    None,
                );
            }
            ArcCurve::Squeezed => {
                let ellipse =
                    EllipseCurve::try_new(origin(), up(), along_x(), 2.0 * ARC_RADIUS, ARC_RADIUS)
                        .expect("an ellipse");
                // The placement takes the angle `t` of the ellipse to the
                // angle `turn * t - TRIM_START` of the circle.
                let (sin, cos) = (-TRIM_START).sin_cos();
                let turn = self.turn();
                let squeeze = Transform::affine([
                    [0.5 * cos, -turn * sin, 0.0, 0.0],
                    [0.5 * sin, turn * cos, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("an invertible map");
                let squeezed = placed(SolvedCurveGeometry::Ellipse(ellipse), squeeze);
                push_curve(&mut ir, curve.clone(), squeezed, None);
            }
        }
        let ends = if self.runs_clockwise() {
            ["end", "start"]
        } else {
            ["start", "end"]
        };
        let [start, end] = ends.map(|key| id(VertexId::mint, "vertex", key));
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, "edge", "arc"),
            carrier: EdgeCarrier::new(Some(curve), range).expect("a range of the curve"),
            ends: Some(EdgeEnds::new(start, end)),
            tolerance: None,
        });
        ir
    }
}

/// `ir` with no solved form of each curve that a construction defines.
#[must_use]
pub fn without_solved_forms(mut ir: CadIr) -> CadIr {
    for curve in &mut ir.geometry.curves {
        if let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry {
            *cache = None;
        }
    }
    ir
}

fn origin() -> Point3 {
    Point3::new(0.0, 0.0, 0.0)
}

fn up() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn along_x() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}

fn circle(axis: Vector3) -> SolvedCurveGeometry {
    circle_from(axis, along_x())
}

/// The circle whose angle 0 lies along `reference`.
fn circle_from(axis: Vector3, reference: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(origin(), axis, reference, ARC_RADIUS).expect("a circle"),
    )
}

fn placed(basis: SolvedCurveGeometry, placement: Transform) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(basis), placement).expect("a placed curve"),
    )
}

fn push_curve(
    ir: &mut CadIr,
    curve: CurveId,
    geometry: SolvedCurveGeometry,
    source_object: Option<SourceObjectAssociation>,
) {
    ir.geometry.curves.push(Curve {
        id: curve,
        geometry: CurveGeometry::Solved(geometry),
        parameter_range: None,
        source_object,
    });
}

/// The source of a curve that only defines another one.
fn support() -> SourceObjectAssociation {
    SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("step"),
        geometry_role: Some(SourceGeometryRole::Support),
        object_id: cadmpeg_core::nonblank_literal!("support"),
        instance_path: Vec::new(),
    }
}

fn push_body(ir: &mut CadIr, kind: BodyKind, shell: impl FnOnce(ShellId, RegionId) -> Shell) {
    let body = id(BodyId::mint, "body", "arc");
    let region = id(RegionId::mint, "region", "arc");
    let shell = shell(id(ShellId::mint, "shell", "arc"), RegionId::clone(&region));
    ir.geometry.regions.push(Region::new(
        region,
        BodyId::clone(&body),
        vec![shell.id.clone()],
    ));
    ir.geometry.shells.push(shell);
    ir.geometry.bodies.push(Body {
        id: body,
        kind,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
}
