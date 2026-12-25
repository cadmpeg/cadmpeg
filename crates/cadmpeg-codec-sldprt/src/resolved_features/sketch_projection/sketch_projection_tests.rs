//! Tests for the `sketch_projection` module.

use super::{FacePlane, SupportFace};
use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

/// A planar face whose loops are `order` of a line loop (0) and a closed
/// NURBS loop (1) whose poles leave the finite range when projected onto
/// the face's diagonal sketch axes. The B-rep holds only the topology of
/// the face's loops.
fn face_with_an_unprojectable_loop(order: &[usize]) -> crate::brep::site::Brep {
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };
    use cadmpeg_ir::units::FinitePoint3;
    let id = |kind: &str, n: u32| format!("sldprt:brep:{kind}#{n}");
    let surface = SurfaceId::mint(id("surf", 1)).unwrap();
    let face = FaceId::mint(id("face", 1)).unwrap();
    let loops = [1, 2].map(|n| LoopId::mint(id("loop", n)).unwrap());
    let coedges = [1, 2].map(|n| CoedgeId::mint(id("coedge", n)).unwrap());
    let edges = [1, 2].map(|n| EdgeId::mint(id("edge", n)).unwrap());
    let curves = [1, 2].map(|n| CurveId::mint(id("curve", n)).unwrap());
    let vertices = [1, 2, 3].map(|n| VertexId::mint(id("vertex", n)).unwrap());
    let points = [1, 2, 3].map(|n| PointId::mint(id("point", n)).unwrap());
    let far = Point3::new(1.5e308, 1.5e308, 0.0);
    let positions = [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0), far];
    let diagonal = Vector3::new(
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
        0.0,
    );
    let brep = crate::brep::site::Brep {
        surfaces: vec![Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    diagonal,
                )
                .unwrap(),
            )),
            source_object: None,
        }],
        curves: vec![
            Curve {
                parameter_range: None,
                id: curves[0].clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    LineCurve::try_new(positions[0], Vector3::new(1.0, 0.0, 0.0)).unwrap(),
                )),
                source_object: None,
            },
            Curve {
                parameter_range: None,
                id: curves[1].clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 0.5, 1.0, 1.0],
                        vec![far, Point3::new(1.6e308, 1.5e308, 0.0), far],
                        None,
                        false,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ],
        faces: vec![Face {
            id: face.clone(),
            shell: ShellId::mint(id("shell", 1)).unwrap(),
            surface,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(
                order.iter().map(|index| loops[*index].clone()).collect(),
            ),
            name: None,
            color: None,
            tolerance: None,
        }],
        loops: (0..2)
            .map(|index| Loop {
                id: loops[index].clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(
                    LoopRing::new(vec![coedges[index].clone()], Vec::new()).unwrap(),
                ),
            })
            .collect(),
        coedges: (0..2)
            .map(|index| Coedge {
                id: coedges[index].clone(),
                owner_loop: loops[index].clone(),
                edge: edges[index].clone(),
                radial_next: coedges[index].clone(),
                sense: Sense::Forward,
                pcurves: Vec::new(),
                use_curve: None,
            })
            .collect(),
        edges: vec![
            Edge {
                id: edges[0].clone(),
                carrier: EdgeCarrier::unbounded(Some(curves[0].clone())),
                ends: Some(EdgeEnds::new(vertices[0].clone(), vertices[1].clone())),
                tolerance: None,
            },
            Edge {
                id: edges[1].clone(),
                carrier: EdgeCarrier::unbounded(Some(curves[1].clone())),
                ends: Some(EdgeEnds::new(vertices[2].clone(), vertices[2].clone())),
                tolerance: None,
            },
        ],
        vertices: (0..3)
            .map(|index| Vertex {
                id: vertices[index].clone(),
                point: points[index].clone(),
                tolerance: None,
            })
            .collect(),
        points: (0..3)
            .map(|index| {
                Point::new(
                    points[index].clone(),
                    FinitePoint3::new(positions[index]).unwrap(),
                    None,
                )
            })
            .collect(),
        ..Default::default()
    };
    let kept_vertices = order
        .iter()
        .flat_map(|index| if *index == 0 { vec![0, 1] } else { vec![2] })
        .map(|index| vertices[index].clone())
        .collect::<Vec<_>>();
    let kept_points = kept_vertices
        .iter()
        .map(|vertex| PointId::mint(vertex.as_str().replace("vertex", "point")).unwrap())
        .collect::<Vec<_>>();
    crate::brep::site::Brep {
        curves: brep
            .curves
            .into_iter()
            .filter(|curve| order.iter().any(|index| curves[*index] == curve.id))
            .collect(),
        loops: brep
            .loops
            .into_iter()
            .filter(|loop_| order.iter().any(|index| loops[*index] == loop_.id))
            .collect(),
        coedges: brep
            .coedges
            .into_iter()
            .filter(|coedge| order.iter().any(|index| coedges[*index] == coedge.id))
            .collect(),
        edges: brep
            .edges
            .into_iter()
            .filter(|edge| order.iter().any(|index| edges[*index] == edge.id))
            .collect(),
        vertices: brep
            .vertices
            .into_iter()
            .filter(|vertex| kept_vertices.contains(&vertex.id))
            .collect(),
        points: brep
            .points
            .into_iter()
            .filter(|point| kept_points.contains(&point.id))
            .collect(),
        ..brep
    }
}

/// The sketches the face of `brep` projects to, and the losses.
fn project(
    brep: &crate::brep::site::Brep,
) -> (
    super::ProjectedSketches,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = cadmpeg_ir::stream_name!("Contents/Config-0-ResolvedFeatures");
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    let mut projected = super::ProjectedSketches::default();
    super::project_brep(
        &ctx,
        brep,
        &super::BrepSketchSource {
            block_offset: 0,
            stream_ordinal: 0,
            stream_offset: 0,
            source_stream: &stream,
            sketch_name: "profile",
            configuration: None,
            native_ref: "sldprt:feature-input:resolved-features#0",
            node_indices: &std::collections::HashMap::new(),
        },
        &mut annotations,
        &mut losses,
        &mut projected,
    )
    .expect("one unprojectable edge does not fail the projection");
    (projected, losses)
}

#[test]
fn a_refused_loop_before_a_projected_loop_leaves_no_profile_in_its_place() {
    let (projected, losses) = project(&face_with_an_unprojectable_loop(&[1, 0]));
    let [sketch] = projected.sketches.as_slice() else {
        panic!("the face states one sketch");
    };
    let [entity] = projected.entities.as_slice() else {
        panic!("the line edge states the one entity");
    };
    assert_eq!(entity.native_ref.as_deref(), Some("0:sldprt:brep:edge#1"));
    assert_eq!(entity.id().as_str(), "sldprt:model:sketch-entity#0:0:0:1");
    assert!(sketch.profiles.is_empty());
    let [given_up] = losses.as_slice() else {
        panic!("the entity of the refused edge is given up: {losses:?}");
    };
    assert_eq!(
        given_up.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(given_up
        .message
        .starts_with("record sldprt:model:sketch-entity#0:0:0:0 given up: "));
    assert!(
        given_up.message.ends_with("; dropped=[]"),
        "{}",
        given_up.message
    );
    assert!(given_up.message.contains("sldprt:brep:edge#2"));
    assert!(given_up.message.contains(&format!(
        "sketch {} states no entity for the edge and no profile for loop \
         sldprt:brep:loop#2 or a later loop of face sldprt:brep:face#1",
        sketch.id
    )));
}

#[test]
fn an_unprojectable_edge_used_twice_in_a_face_is_charged_once() {
    use cadmpeg_ir::ids::CoedgeId;
    use cadmpeg_ir::topology::{Coedge, LoopBoundary, LoopRing, Sense};
    let mut brep = face_with_an_unprojectable_loop(&[0, 1]);
    let refused = brep.coedges[1].clone();
    let second = Coedge {
        id: CoedgeId::mint("sldprt:brep:coedge#3").unwrap(),
        sense: Sense::Reversed,
        ..refused.clone()
    };
    brep.loops[1].boundary = LoopBoundary::Ring(
        LoopRing::new(vec![refused.id.clone(), second.id.clone()], Vec::new()).unwrap(),
    );
    brep.coedges.push(second);
    let (projected, losses) = project(&brep);
    let [sketch] = projected.sketches.as_slice() else {
        panic!("the face states one sketch");
    };
    assert_eq!(sketch.profiles.len(), 1);
    let [given_up] = losses.as_slice() else {
        panic!("the entity of the refused edge is given up once: {losses:?}");
    };
    assert!(given_up
        .message
        .starts_with("record sldprt:model:sketch-entity#0:0:0:1 given up: "));
}

/// The sketch on the plane through `origin` with direction `normal`.
fn sketch_on(origin: [f64; 3], normal: [f64; 3]) -> Sketch {
    Sketch {
        id: SketchId::mint("synthetic:test:id#plane-sketch").unwrap(),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(normal[0], normal[1], normal[2]),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("an orthonormal sketch frame"),
        profiles: SketchProfiles::default(),
        native_ref: None,
    }
}

/// The support-face snapshot of `faces` faces, whose planar ones lie on
/// `planes`.
fn snapshot(planes: &[([f64; 3], [f64; 3])], faces: usize) -> SupportFace {
    SupportFace {
        native_ref: "sldprt:feature-input:resolved-features#0".to_owned(),
        stream_ordinal: 1,
        stream_offset: 4096,
        faces,
        planes: planes
            .iter()
            .map(|(origin, normal)| FacePlane {
                origin: Point3::new(origin[0], origin[1], origin[2]),
                normal: Vector3::new(normal[0], normal[1], normal[2]),
            })
            .collect(),
    }
}

/// The losses `snapshots` charge against `sketches`.
fn support_losses(snapshots: &[SupportFace], sketches: &[Sketch]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    super::note_support_faces(snapshots, sketches, &mut losses);
    losses
}

#[test]
fn a_snapshot_face_off_the_sketch_plane_charges_the_retention() {
    let sketches = [sketch_on([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])];
    let snapshots = [snapshot(&[([0.0, 0.0, 0.001], [0.0, 0.0, 1.0])], 1)];
    let losses = support_losses(&snapshots, &sketches);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::SldprtLossCode::FeatureInputSupportFaceRetained.kind()
    );
}
