// SPDX-License-Identifier: Apache-2.0
//! Loops that are one point edge at the apex of a cone or the pole of a
//! sphere.

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, DegenerateCurve, PlaneSurface, SphereSurface,
};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use super::super::{export, Exported};
use crate::brep::convert::nurbs_only;

/// Half angle of the cones of `sheet`.
const HALF_ANGLE: f64 = std::f64::consts::FRAC_PI_6;

/// The surface of the face of `sheet`. Each holds the circle of radius 1
/// about `z` at `z = 0`.
#[derive(Clone, Copy, Debug)]
enum Carrier {
    /// The cone of radius 1 at the origin about `−z` that narrows up `+z` at
    /// `HALF_ANGLE` to its apex.
    Cone,
    /// The same locus as `Cone`, about `+z` with half angle `−HALF_ANGLE`.
    FlippedCone,
    /// As `Cone`, with half angle `HALF_ANGLE + π`.
    FoldedCone,
    /// The same locus as `Cone`, with radius 0 at its apex.
    ApexCone,
    /// The unit sphere about the origin, at its pole on `+z`.
    Sphere,
    /// The unit sphere about the origin, at its pole on `−z`.
    LowerSphere,
    /// The plane `z = 1`.
    Plane,
}

/// The form of the inner loop of `sheet`.
#[derive(Clone, Copy, Debug)]
enum Apex {
    /// One coedge of an edge closed on its vertex at `apex_point`, on a
    /// degenerate curve at that vertex.
    Point,
    /// As `Point`, on a degenerate curve `0.5` above the vertex, with edge
    /// tolerance `1`.
    WithinTolerance,
    /// As `Point`, with the vertex and its curve `0.4` above `apex_point`,
    /// and vertex tolerance `1`.
    VertexTolerance,
    /// As `Point`, with the vertex and its curve `0.4` above `apex_point`,
    /// and edge tolerance `1`.
    EdgeToleranceGap,
    /// As `Point`, on a degenerate curve `0.5` above the vertex.
    Off,
    /// As `Point`, with the vertex and the curve at `(0, 0, 5)`.
    OffSurface,
    /// As `Point`, on no curve.
    Curveless,
    /// As `Point`, from the vertex to the base vertex.
    Open,
    /// As `Point`, with a pole at the vertex after the coedge.
    Pole,
    /// As `Point`, with a line pcurve on the coedge.
    Pcurve,
    /// Two coedges of two edges of form `Point`.
    Twice,
    /// As `Point`, with a second coedge of the edge in a third loop, next
    /// about the edge to each other.
    Shared,
    /// As `Shared`, with each coedge next about the edge to itself.
    SeparateRings,
    /// As `Point`, listed as the outer loop of the face.
    First,
}

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:cone#{key}")).expect("identity grammar")
}

/// The apex of the cones, or the pole of the sphere, at which the inner
/// loop lies; on `Plane`, a point of the plane.
fn apex_point(carrier: Carrier) -> Point3 {
    match carrier {
        Carrier::Cone | Carrier::FlippedCone | Carrier::FoldedCone | Carrier::ApexCone => {
            Point3::new(0.0, 0.0, 1.0 / HALF_ANGLE.tan())
        }
        Carrier::Sphere | Carrier::Plane => Point3::new(0.0, 0.0, 1.0),
        Carrier::LowerSphere => Point3::new(0.0, 0.0, -1.0),
    }
}

fn surface(carrier: Carrier) -> SolvedSurfaceGeometry {
    let (origin, up, down, reference) = (
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let cone = |origin, axis, radius, angle| {
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, axis, reference, radius, 1.0, angle).expect("cone"),
        )
    };
    match carrier {
        Carrier::Cone => cone(origin, down, 1.0, HALF_ANGLE),
        Carrier::FlippedCone => cone(origin, up, 1.0, -HALF_ANGLE),
        Carrier::FoldedCone => cone(origin, down, 1.0, HALF_ANGLE + std::f64::consts::PI),
        Carrier::ApexCone => cone(apex_point(carrier), down, 0.0, HALF_ANGLE),
        Carrier::Sphere | Carrier::LowerSphere => SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, up, reference, 1.0).expect("sphere"),
        ),
        Carrier::Plane => SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(apex_point(carrier), up, reference).expect("plane"),
        ),
    }
}

/// A sheet on `carrier` whose outer loop is the base circle and whose inner
/// loop has form `apex`.
fn sheet(carrier: Carrier, apex: Apex) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(surface(carrier)),
    });
    let at = apex_point(carrier);
    let top = match apex {
        Apex::OffSurface => Point3::new(0.0, 0.0, 5.0),
        Apex::VertexTolerance | Apex::EdgeToleranceGap => Point3::new(at.x, at.y, at.z + 0.4),
        _ => at,
    };
    let length = |value: f64| PositiveLength::new(value).expect("tolerance");
    let vertex_tolerance = matches!(apex, Apex::VertexTolerance).then(|| length(1.0));
    for (key, position, tolerance) in [
        ("base", Point3::new(1.0, 0.0, 0.0), None),
        ("apex", top, vertex_tolerance),
    ] {
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            FinitePoint3::new(position).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance,
        });
    }
    let degenerate = |at: Point3| {
        Some(SolvedCurveGeometry::Degenerate(
            DegenerateCurve::try_new(at).expect("finite point"),
        ))
    };
    let base = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("circle"),
    );
    let apex_curve = match apex {
        Apex::Off | Apex::WithinTolerance => degenerate(Point3::new(top.x, top.y, top.z + 0.5)),
        Apex::Curveless => None,
        _ => degenerate(top),
    };
    let apex_end = if matches!(apex, Apex::Open) {
        "base"
    } else {
        "apex"
    };
    let edge_tolerance =
        matches!(apex, Apex::WithinTolerance | Apex::EdgeToleranceGap).then(|| length(1.0));
    let full = Some([0.0, std::f64::consts::TAU]);
    let mut edges = vec![
        ("base", Some(base), "base", "base", full, None),
        (
            "apex",
            apex_curve.clone(),
            "apex",
            apex_end,
            None,
            edge_tolerance,
        ),
    ];
    if matches!(apex, Apex::Twice) {
        edges.push(("again", apex_curve, "apex", "apex", None, None));
    }
    for (key, geometry, start, end, range, tolerance) in edges {
        let curve = geometry.map(|geometry| {
            ir.geometry.curves.push(Curve {
                id: id(CurveId::mint, key),
                source_object: None,
                parameter_range: None,
                geometry: CurveGeometry::Solved(geometry),
            });
            id(CurveId::mint, key)
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, key),
            carrier: EdgeCarrier::new(curve, range).expect("carrier"),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, start),
                id(VertexId::mint, end),
            )),
            tolerance,
        });
    }
    if matches!(apex, Apex::Pcurve) {
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, "apex"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
                    .expect("pcurve line"),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
    }
    // (coedge, edge, loop, next coedge about the edge)
    let mut coedges = vec![
        ("base", "base", "outer", "base"),
        ("apex", "apex", "inner", "apex"),
    ];
    match apex {
        Apex::Twice => coedges.push(("again", "again", "inner", "again")),
        Apex::Shared => {
            coedges[1].3 = "twin";
            coedges.push(("twin", "apex", "other", "apex"));
        }
        Apex::SeparateRings => coedges.push(("twin", "apex", "other", "twin")),
        _ => {}
    }
    for (key, edge, owner, next) in &coedges {
        let pcurves = if matches!(apex, Apex::Pcurve) && *key == "apex" {
            vec![PcurveUse {
                pcurve: id(PcurveId::mint, "apex"),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).expect("range")),
            }]
        } else {
            Vec::new()
        };
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, key),
            owner_loop: id(LoopId::mint, owner),
            edge: id(EdgeId::mint, edge),
            radial_next: id(CoedgeId::mint, next),
            sense: Sense::Forward,
            pcurves,
            use_curve: None,
        });
    }
    let poles = |owner: &str| {
        if matches!(apex, Apex::Pole) && owner == "inner" {
            vec![AnchoredVertexUse {
                vertex: id(VertexId::mint, "apex"),
                after: id(CoedgeId::mint, "apex"),
                pcurves: Vec::new(),
            }]
        } else {
            Vec::new()
        }
    };
    let owners: &[&str] = match apex {
        Apex::Shared | Apex::SeparateRings => &["outer", "inner", "other"],
        Apex::First => &["inner", "outer"],
        _ => &["outer", "inner"],
    };
    for owner in owners {
        let ring = coedges
            .iter()
            .filter(|coedge| coedge.2 == *owner)
            .map(|coedge| id(CoedgeId::mint, coedge.0))
            .collect();
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, owner),
            face: id(FaceId::mint, "face"),
            boundary: LoopBoundary::Ring(LoopRing::new(ring, poles(owner)).expect("ring")),
        });
    }
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(
            id(LoopId::mint, owners[0]),
            owners[1..]
                .iter()
                .map(|owner| id(LoopId::mint, owner))
                .collect(),
        ),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

fn exported(carrier: Carrier, apex: Apex) -> Exported {
    let ir = sheet(carrier, apex);
    let index = ModelIndex::new_model_only(&ir);
    let mut tessellator =
        cadmpeg_tessellate::Tessellator::new(&ir, cadmpeg_tessellate::Options::default());
    export(&index, &ir.geometry.bodies[0], &mut tessellator.batch()).expect("the sheet has a face")
}

/// A loop after the first loop of its face that is one coedge of a point
/// edge at the apex of an analytic cone or the pole of an analytic sphere
/// bounds the face at that point: the codec writes it as a vertex loop
/// there, with no edge for it (spec §17.2), and the body converts with trim
/// curves.
#[test]
fn a_loop_of_one_point_edge_at_an_apex_or_pole_is_written_as_a_vertex_loop() {
    for (carrier, apex) in [
        (Carrier::Cone, Apex::Point),
        (Carrier::FlippedCone, Apex::Point),
        (Carrier::FoldedCone, Apex::Point),
        (Carrier::ApexCone, Apex::Point),
        (Carrier::Cone, Apex::WithinTolerance),
        (Carrier::Cone, Apex::VertexTolerance),
        (Carrier::Sphere, Apex::Point),
        (Carrier::LowerSphere, Apex::Point),
    ] {
        let case = format!("{carrier:?} {apex:?}");
        let exported = exported(carrier, apex);
        let brep = &exported.brep;
        assert!(brep.valid, "{case}");
        let [outer, inner] = brep.faces[0].loops[..] else {
            panic!("{case}: {:?}", brep.faces[0].loops);
        };
        assert_eq!(brep.loops[outer].oriented_edges.len(), 1, "{case}");
        let inner = &brep.loops[inner];
        assert!(
            inner.oriented_edges.is_empty() && inner.poles.is_empty(),
            "{case}"
        );
        let vertex = brep.vertices[inner.vertex.expect("the apex vertex")];
        let expected = apex_point(carrier);
        let lift = if matches!(apex, Apex::VertexTolerance) {
            0.4
        } else {
            0.0
        };
        assert_eq!(
            vertex,
            [expected.x, expected.y, expected.z + lift],
            "{case}"
        );
        assert_eq!(brep.edges.len(), 1, "{case}");
        let converted = nurbs_only(brep).expect("the sheet converts");
        assert!(converted.trimmed, "{case}");
    }
}

/// Each other loop keeps one edgeuse per coedge, and each edge its record.
#[test]
fn a_loop_that_is_not_one_point_edge_at_an_apex_or_pole_keeps_its_edgeuses() {
    for (carrier, apex, edgeuses, edges) in [
        (Carrier::Cone, Apex::Off, 1, 2),
        (Carrier::Cone, Apex::OffSurface, 1, 2),
        (Carrier::Cone, Apex::EdgeToleranceGap, 1, 2),
        (Carrier::Plane, Apex::Point, 1, 2),
        (Carrier::Cone, Apex::Curveless, 1, 2),
        (Carrier::Cone, Apex::Open, 1, 2),
        (Carrier::Cone, Apex::Pole, 1, 2),
        (Carrier::Cone, Apex::Pcurve, 1, 2),
        (Carrier::Cone, Apex::Twice, 2, 3),
        (Carrier::Cone, Apex::Shared, 1, 2),
        (Carrier::Cone, Apex::SeparateRings, 1, 2),
        (Carrier::Cone, Apex::First, 1, 2),
    ] {
        let case = format!("{carrier:?} {apex:?}");
        let brep = exported(carrier, apex).brep;
        let position = usize::from(!matches!(apex, Apex::First));
        let inner = &brep.loops[brep.faces[0].loops[position]];
        assert_eq!(inner.vertex, None, "{case}");
        assert_eq!(inner.oriented_edges.len(), edgeuses, "{case}");
        assert_eq!(brep.edges.len(), edges, "{case}");
    }
}
