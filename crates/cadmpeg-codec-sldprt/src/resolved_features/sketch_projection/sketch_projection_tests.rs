//! Tests for the `sketch_projection` module.

use super::super::curves::{resolve_connected_marker_arcs, resolve_slot_marker_arcs};
use super::super::LEGACY_EXTENDED_SKETCH_MARKER;
use super::{FacePlane, SupportFace};
use crate::design_read::sketches::{
    Sketch, SketchGeometry, SketchGeometryDefinition, SketchPlacement, SketchProfiles,
};
use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};

const EPS_ARC_CONNECT: f64 = 1.0e-9;

#[test]
fn indexed_arc_uses_its_consecutive_middle_point_as_center() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let point = |id: &str, offset: u64, position| {
        crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position }).unwrap(),
        )
        .with_native_ref(Some(format!("native:{offset}")))
    };
    let mut entities = vec![
        point("synthetic:test:id#start", 100, Point2::new(1.0, 0.0)),
        point("synthetic:test:id#center", 200, Point2::new(0.0, 0.0)),
        point("synthetic:test:id#end", 300, Point2::new(0.0, 1.0)),
        crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#arc").unwrap(),
            sketch,
            SketchGeometry::try_from(SketchGeometryDefinition::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:2")
                    .expect("nonempty source identity"),
            })
            .unwrap(),
        )
        .with_native_ref(Some("native:400".into()))
        .with_endpoint_refs(vec!["native:100".into(), "native:300".into()]),
    ];

    resolve_connected_marker_arcs(&mut entities, EPS_ARC_CONNECT);

    assert_eq!(
        entities[3].geometry,
        SketchGeometry::try_from(SketchGeometryDefinition::Arc {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(1.0).unwrap(),
            start_angle: Angle::new(0.0).unwrap(),
            end_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        })
        .unwrap()
    );
}

fn slot_cycle_fixture() -> (
    Vec<u8>,
    [SketchInputEntity; 11],
    Vec<crate::design_read::sketches::SketchEntity>,
) {
    let slot_offset = 500;
    let mut payload = vec![0; slot_offset + 140];
    let declaration = b"\xff\xff\x01\x00\x08\x00sgSlot_c\0\0\0\0\x01\0\0\0";
    payload[slot_offset - declaration.len()..slot_offset].copy_from_slice(declaration);
    payload[slot_offset..slot_offset + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[slot_offset + 5..slot_offset + 13].fill(0xff);
    payload[slot_offset + 13..slot_offset + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[slot_offset + 23..slot_offset + 29]
        .copy_from_slice(&[0x05, 0x00, 0x01, 0x00, 0x01, 0x00]);
    payload[slot_offset + 31..slot_offset + 39]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[slot_offset + 48..slot_offset + 56].copy_from_slice(&1.0f64.to_le_bytes());
    for (index, (tag, id)) in [
        (0x8156_u16, 0_u16),
        (0x814c, 3),
        (0x8156, 1),
        (0x8156, 2),
        (0x8294, 0),
        (0x8294, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let start = slot_offset + 64 + index * 12;
        payload[start..start + 2].copy_from_slice(&tag.to_le_bytes());
        payload[start + 2..start + 4].copy_from_slice(&id.to_le_bytes());
        payload[start + 4..start + 8].fill(0xff);
    }

    let input = |id: &str, offset, kind, coordinates_m: Option<[f64; 2]>| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, 0, offset, kind);
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker.state_value = cadmpeg_ir::scalar::FiniteReal::new(1.0);
        constructed_marker.coordinates_m =
            coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
        constructed_marker.links = None;
        constructed_marker
    };
    let inputs = [
        input("center-left", 100, SketchInputKind::Point, Some([0.0, 0.0])),
        input(
            "center-right",
            110,
            SketchInputKind::Point,
            Some([2.0, 0.0]),
        ),
        input("left-top", 120, SketchInputKind::Point, Some([0.0, 1.0])),
        input("right-top", 130, SketchInputKind::Point, Some([2.0, 1.0])),
        input(
            "left-bottom",
            140,
            SketchInputKind::Point,
            Some([0.0, -1.0]),
        ),
        input(
            "right-bottom",
            150,
            SketchInputKind::Point,
            Some([2.0, -1.0]),
        ),
        input("top", 200, SketchInputKind::LineOrCircle, None),
        input("bottom", 210, SketchInputKind::LineOrCircle, None),
        input("right", 220, SketchInputKind::Arc, None),
        input("left", 230, SketchInputKind::Arc, None),
        input(
            "slot",
            cadmpeg_core::decode::u64_from_index(slot_offset),
            SketchInputKind::Point,
            None,
        ),
    ];
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let point = |id: &str, position| {
        crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#model:{id}")).unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position }).unwrap(),
        )
        .with_native_ref(Some(id.into()))
    };
    let curve = |id: &str, geometry, endpoint_refs: &[&str]| {
        crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#model:{id}")).unwrap(),
            sketch.clone(),
            geometry,
        )
        .with_native_ref(Some(id.into()))
        .with_endpoint_refs(endpoint_refs.iter().map(|id| (*id).into()).collect())
    };
    let entities = vec![
        point("center-left", Point2::new(0.0, 0.0)),
        point("center-right", Point2::new(2.0, 0.0)),
        point("left-top", Point2::new(0.0, 1.0)),
        point("right-top", Point2::new(2.0, 1.0)),
        point("left-bottom", Point2::new(0.0, -1.0)),
        point("right-bottom", Point2::new(2.0, -1.0)),
        curve(
            "top",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 1.0),
                end: Point2::new(2.0, 1.0),
            })
            .unwrap(),
            &["left-top", "right-top"],
        ),
        curve(
            "bottom",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, -1.0),
                end: Point2::new(2.0, -1.0),
            })
            .unwrap(),
            &["left-bottom", "right-bottom"],
        ),
        curve(
            "right",
            SketchGeometry::try_from(SketchGeometryDefinition::Arc {
                center: Point2::new(2.0, 0.0),
                radius: Length::new(1.0).unwrap(),
                start_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                end_angle: Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
            })
            .unwrap(),
            &["right-top", "right-bottom"],
        ),
        curve(
            "left",
            SketchGeometry::try_from(SketchGeometryDefinition::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new("sldprt:marker-geometry:2")
                    .expect("nonempty source identity"),
            })
            .unwrap(),
            &[],
        ),
    ];

    (payload, inputs, entities)
}

#[test]
fn slot_cycle_supplies_the_missing_cap_endpoints_and_center() {
    let (payload, inputs, mut entities) = slot_cycle_fixture();
    let markers = inputs.iter().collect::<Vec<_>>();

    resolve_slot_marker_arcs(&payload, &markers, &mut entities, EPS_ARC_CONNECT);

    assert_eq!(
        entities[9].endpoint_refs,
        ["left-top".to_string(), "left-bottom".to_string()]
    );
    assert!(matches!(*entities[9].geometry.definition(),
        SketchGeometryDefinition::Arc {
            center,
            radius,
            ..
        } if center == Point2::new(0.0, 0.0) && radius.get() == 1.0
    ));
}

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
            non_boundary_wires: Vec::new(),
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
fn a_face_whose_only_loop_is_refused_gives_up_its_sketch() {
    let (projected, losses) = project(&face_with_an_unprojectable_loop(&[1]));
    assert!(projected.sketches.is_empty());
    assert!(projected.entities.is_empty());
    let [given_up] = losses.as_slice() else {
        panic!("the sketch is given up with the entity of the refused edge: {losses:?}");
    };
    assert_eq!(
        given_up.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(given_up.message.starts_with(
        "record sldprt:model:sketch#0:0:0 stream=\"Contents/Config-0-ResolvedFeatures\" \
         offset=0 given up: no edge of its face projects to a sketch entity"
    ));
    assert!(!given_up.message.contains("sldprt:brep:"));
    assert!(given_up
        .message
        .ends_with("; dropped=[sldprt:model:sketch-entity#0:0:0:0]"));
}

#[test]
fn an_unprojectable_edge_costs_its_loop_profile_and_keeps_the_sketch() {
    let (projected, losses) = project(&face_with_an_unprojectable_loop(&[0, 1]));
    let [sketch] = projected.sketches.as_slice() else {
        panic!("the face states one sketch");
    };
    let [entity] = projected.entities.as_slice() else {
        panic!("the line edge states the one entity");
    };
    assert_eq!(entity.native_ref.as_deref(), Some("0:sldprt:brep:edge#1"));
    assert_eq!(sketch.profiles.len(), 1);
    assert_eq!(sketch.profiles[0].len(), 1);
    assert_eq!(sketch.profiles[0][0].entity, *entity.id());
    let [given_up] = losses.as_slice() else {
        panic!("the entity of the refused edge is given up: {losses:?}");
    };
    assert_eq!(
        given_up.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert!(given_up
        .message
        .starts_with("record sldprt:model:sketch-entity#0:0:0:1 given up: "));
    assert!(
        given_up.message.ends_with("; dropped=[]"),
        "{}",
        given_up.message
    );
    assert!(given_up.message.contains("sldprt:brep:edge#2"));
    assert!(given_up.message.contains("sldprt:brep:loop#2"));
    assert!(given_up.message.contains(sketch.id.as_str()));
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

#[test]
fn a_line_end_at_an_ellipse_vertex_moves_to_the_ellipse_end() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity = |id: &str, definition, refs: [&str; 2]| {
        crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(definition).unwrap(),
        )
        .with_endpoint_refs(refs.map(str::to_owned).into())
    };
    let ellipse = entity(
        "synthetic:test:id#ellipse",
        SketchGeometryDefinition::Ellipse {
            center: Point2::new(0.0, 0.0),
            major_angle: Angle::new(0.0).unwrap(),
            radii: crate::design_read::sketches::EllipseRadii {
                major_radius: Length::new(1.0).unwrap(),
                minor_radius: Length::new(0.5).unwrap(),
            },
            bounds: Some([
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            ]),
        },
        ["v0", "v1"],
    );
    let near = entity(
        "synthetic:test:id#near",
        SketchGeometryDefinition::Line {
            start: Point2::new(-2.0, 0.5),
            end: Point2::new(0.00003, 0.5),
        },
        ["v2", "v1"],
    );
    let far = entity(
        "synthetic:test:id#far",
        SketchGeometryDefinition::Line {
            start: Point2::new(1.5, 0.0),
            end: Point2::new(3.0, 0.0),
        },
        ["v0", "v3"],
    );
    let mut entities = vec![ellipse, near, far];
    super::join_line_ends_to_curves(&mut entities).unwrap();
    let ends = |index: usize| match entities[index].geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => (start.get(), end.get()),
        _ => panic!("unexpected branch"),
    };
    let (_, end) = ends(1);
    assert!(end.u.abs() < 1e-12 && (end.v - 0.5).abs() < 1e-12);
    assert_eq!(ends(2), (Point2::new(1.5, 0.0), Point2::new(3.0, 0.0)));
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
fn a_snapshot_face_on_a_sketch_plane_charges_no_loss() {
    let sketches = [sketch_on([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])];
    let snapshots = [snapshot(&[([40.0, 25.0, 0.0], [0.0, 0.0, -1.0])], 1)];
    assert!(support_losses(&snapshots, &sketches).is_empty());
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

#[test]
fn a_snapshot_face_on_the_sketch_plane_at_another_direction_charges_no_loss() {
    let sketches = [sketch_on([0.0, 25.0, 0.0], [0.0, 1.0, 0.0])];
    let snapshots = [snapshot(&[([40.0, 25.0, 20.0], [0.0, -1.0, 0.0])], 1)];
    assert!(support_losses(&snapshots, &sketches).is_empty());
}

#[test]
fn a_snapshot_on_two_planes_charges_the_retention() {
    let sketches = [sketch_on([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])];
    let snapshots = [snapshot(
        &[
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 5.0], [0.0, 0.0, 1.0]),
        ],
        2,
    )];
    assert_eq!(support_losses(&snapshots, &sketches).len(), 1);
}

#[test]
fn a_snapshot_with_a_face_off_its_plane_charges_the_retention() {
    let sketches = [sketch_on([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])];
    let snapshots = [snapshot(&[([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])], 2)];
    assert_eq!(support_losses(&snapshots, &sketches).len(), 1);
}

#[test]
fn a_snapshot_off_the_plane_of_an_unresolved_sketch_charges_the_retention() {
    let mut sketches = [sketch_on([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])];
    sketches[0].placement = SketchPlacement::Unresolved {};
    let snapshots = [snapshot(&[([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])], 1)];
    assert_eq!(support_losses(&snapshots, &sketches).len(), 1);
}
