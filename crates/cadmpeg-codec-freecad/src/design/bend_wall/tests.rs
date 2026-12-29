// SPDX-License-Identifier: Apache-2.0
//! The section a wall's properties give, against sections worked by hand.

use super::*;

const EPS: f64 = 1.0e-12;

fn wall(degrees: f64, datum: HeightDatum, position: BendPosition) -> ReadWall {
    let zero = NonNegativeLength::new(0.0).expect("zero");
    ReadWall {
        edges: ReadSelection {
            property: "base".to_owned(),
            links: Vec::new(),
        },
        length: PositiveLength::new(20.0).expect("length"),
        datum,
        angle: Angle::new(degrees.to_radians()).expect("angle"),
        radius: PositiveLength::new(1.0).expect("radius"),
        position,
        gaps: Gaps {
            gap1: zero,
            gap2: zero,
            swapped: false,
        },
        relief: None,
        k_factor: None,
        corner: None,
        unfold: false,
        flat: None,
    }
}

fn assert_corners(wall: &ReadWall, expected: [[f64; 2]; 6]) {
    let section = section(wall, 2.0).expect("section");
    for (corner, expected) in section.corners.iter().zip(expected) {
        for (value, expected) in corner.iter().zip(expected) {
            assert!((value - expected).abs() < EPS, "{:?}", section.corners);
        }
    }
}

#[test]
fn an_outer_sharp_length_runs_from_the_outer_face_of_the_plate() {
    assert_corners(
        &wall(90.0, HeightDatum::OuterSharp, BendPosition::MaterialInside),
        [
            [-3.0, 0.0],
            [-3.0, -2.0],
            [-2.0, 1.0],
            [0.0, 1.0],
            [-2.0, 18.0],
            [0.0, 18.0],
        ],
    );
}

#[test]
fn an_inner_sharp_length_runs_from_the_inner_face_of_the_plate() {
    assert_corners(
        &wall(90.0, HeightDatum::InnerSharp, BendPosition::AtEdge),
        [
            [0.0, 0.0],
            [0.0, -2.0],
            [1.0, 1.0],
            [3.0, 1.0],
            [1.0, 20.0],
            [3.0, 20.0],
        ],
    );
}

#[test]
fn an_acute_bend_inside_the_edge_starts_one_outer_radius_from_it() {
    let half_root = 0.5 * 3.0_f64.sqrt();
    let tip = [3.0f64.sqrt() - 3.0 + 10.0, 20.0 * half_root - 2.0];
    assert_corners(
        &wall(
            60.0,
            HeightDatum::OuterSharp,
            BendPosition::OuterRadiusInside,
        ),
        [
            [-3.0, 0.0],
            [-3.0, -2.0],
            [half_root - 3.0, 0.5],
            [3.0 * half_root - 3.0, -0.5],
            [tip[0] - 2.0 * half_root, tip[1] + 1.0],
            tip,
        ],
    );
}

#[test]
fn a_bend_that_takes_the_whole_length_has_no_section() {
    let mut short = wall(90.0, HeightDatum::OuterSharp, BendPosition::AtEdge);
    short.length = PositiveLength::new(3.0).expect("length");
    assert!(section(&short, 2.0).is_none());
}

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("fcstd:design:feature#{name}")).expect("feature id")
}

fn read_feature(name: &str, operation: ReadOperation) -> ReadFeature {
    ReadFeature {
        geometry: None,
        id: feature_id(name),
        object: name.to_owned(),
        kind: String::new(),
        name: None,
        ordinal: 0,
        suppressed: None,
        refine: None,
        fuzzy: None,
        operation,
        state: BTreeMap::new(),
        outputs: Vec::new(),
        dependencies: Vec::new(),
    }
}

#[test]
fn a_member_starts_from_the_last_member_that_can_change_the_body() {
    let features = [
        read_feature("Plate", ReadOperation::Stored),
        read_feature("Wall", ReadOperation::Native(BTreeMap::new())),
        read_feature("Table", ReadOperation::Spreadsheet),
        read_feature("Fold", ReadOperation::Stored),
    ];
    let body = ReadBody {
        children: ["Plate", "Wall", "Table", "Unread", "Fold"]
            .map(feature_id)
            .to_vec(),
        tip: Some(feature_id("Fold")),
    };
    let found = entering(&[body], &features);
    let of = |name: &str| found.get(&feature_id(name)).map(String::as_str);
    assert_eq!(of("Plate"), None);
    assert_eq!(of("Wall"), Some("Plate"));
    assert_eq!(of("Table"), Some("Wall"));
    assert_eq!(of("Fold"), Some("Wall"));
}

#[test]
fn stored_shapes_places_wire_edges_and_free_vertices_of_a_transformed_body() {
    use cadmpeg_ir::ids::{BodyId, EdgeId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{
        Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, ShellMember, Vertex,
    };

    let mut ir = CadIr::empty();
    let body_id = BodyId::mint("fcstd:brep:body#0".to_owned()).unwrap();
    let region_id = RegionId::mint("fcstd:brep:region#0".to_owned()).unwrap();
    let shell_id = ShellId::mint("fcstd:brep:shell#0".to_owned()).unwrap();
    let r = |v: f64| FiniteReal::new(v).unwrap();
    let mut body = Body::new(body_id.clone(), BodyKind::Wire);
    body.transform = Some(Transform::from_finite_rows([
        [r(1.0), r(0.0), r(0.0), r(10.0)],
        [r(0.0), r(1.0), r(0.0), r(20.0)],
        [r(0.0), r(0.0), r(1.0), r(30.0)],
    ]));
    ir.geometry.bodies.push(body);
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id,
        vec![shell_id.clone()],
    ));
    let add_vertex = |ir: &mut CadIr, name: &str, p: [f64; 3]| {
        let pid = PointId::mint(format!("fcstd:brep:point#{name}")).unwrap();
        let vid = VertexId::mint(format!("fcstd:brep:vertex#{name}")).unwrap();
        ir.geometry.points.push(Point::new(
            pid.clone(),
            FinitePoint3::new(Point3::new(p[0], p[1], p[2])).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        vid
    };
    let v0 = add_vertex(&mut ir, "0", [1.0, 2.0, 3.0]);
    let v1 = add_vertex(&mut ir, "1", [4.0, 5.0, 6.0]);
    let free = add_vertex(&mut ir, "free", [7.0, 8.0, 9.0]);
    let edge_id = EdgeId::mint("fcstd:brep:edge#0".to_owned()).unwrap();
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v0, v1)),
        ..Edge::new(edge_id.clone(), EdgeCarrier::new(None, None).unwrap())
    });
    ir.geometry.shells.push(Shell {
        members: vec![
            ShellMember::WireEdge {
                id: edge_id.clone(),
            },
            ShellMember::FreeVertex { id: free.clone() },
        ],
        ..Shell::new(shell_id, region_id)
    });
    let occurrences = [cadmpeg_brep::topology_transfer::TopologyOccurrence {
        property: "shape".to_owned(),
        indexed_name: "Vertex",
        source_index: 1,
        topology_id: free.as_str().to_owned(),
    }];
    let stored = StoredShapes::new(&ir, &[], &occurrences);
    assert_eq!(
        stored.ends(edge_id.as_str()),
        Some([Point3::new(11.0, 22.0, 33.0), Point3::new(14.0, 25.0, 36.0)])
    );
    assert_eq!(
        stored.vertices.get("shape").map(Vec::as_slice),
        Some([Point3::new(17.0, 28.0, 39.0)].as_slice())
    );
}
