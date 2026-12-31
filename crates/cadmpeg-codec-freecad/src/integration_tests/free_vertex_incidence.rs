// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::DecodeResult;

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{assert_valid_document, decode_entries};
use cadmpeg_brep::{Tables, TextShapeKind};

const SHAPE: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 0
0 1 0 0
0 0 1 0
1
1 0 0 0
0 1 0 0
0 0 1 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 5
Ve 0.0000001 0 0 0 0 0 1001000 *
Ve 0.0000001 1 0 0 0 0 1001000 *
Ve 0.0000001 0 0 0 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 1 0 1001000 +5 0 -4 0 *
Co 1001000 +5 0 +2 0 *
+1 0 *";

fn decode(shape: &str) -> DecodeResult {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property>
</Properties></Object></ObjectData></Document>"#;
    decode_entries(&[("Document.xml", document), ("Shape.brp", shape.as_bytes())])
        .expect("synthetic compound decodes")
}

fn assert_incidence(shape: &str, free_vertices: usize, vertices: usize, losses: usize) {
    let decoded = decode(shape);
    let ir = decoded.ir();
    assert_valid_document(ir);
    let payloads = crate::test_support::shape_payloads(ir);
    let tables = Tables::from_shape(&payloads[0].payload).expect("shape tables");
    let compound = tables
        .tshapes
        .iter()
        .find(|shape| shape.kind() == TextShapeKind::Compound)
        .expect("native compound");
    assert_eq!(compound.children.len(), 1 + losses.max(1));
    assert!(compound
        .children
        .iter()
        .any(|child| tables.tshapes[child.shape - 1].kind() == TextShapeKind::Vertex));

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert_eq!(ir.geometry.vertices.len(), vertices);
    assert_eq!(ir.geometry.points.len(), vertices);
    assert_eq!(ir.geometry.shells.len(), 1 + free_vertices);
    assert_eq!(ir.geometry.regions.len(), 1 + free_vertices);
    let free: Vec<_> = ir
        .geometry
        .shells
        .iter()
        .flat_map(cadmpeg_ir::topology::Shell::free_vertices)
        .collect();
    assert_eq!(free.len(), free_vertices);
    let ends = ir.geometry.edges[0].ends.as_ref().expect("bounded edge");
    assert!(free.iter().all(|id| **id != ends.start && **id != ends.end));
    let code = FreecadLossCode::TopologyFreeVertexIncidenceRetained
        .note("")
        .code;
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .count(),
        losses,
    );
}

#[test]
fn shared_endpoint_keeps_geometry_and_omits_free_containers_in_either_order() {
    assert_incidence(SHAPE, 0, 2, 1);
    assert_incidence(&SHAPE.replace("+5 0 +2 0 *", "+2 0 +5 0 *"), 0, 2, 1);
}

#[test]
fn coincident_distinct_vertex_keeps_its_free_identity() {
    assert_incidence(
        &SHAPE.replace("Co 1001000 +5 0", "Co 1001000 +3 0"),
        1,
        3,
        0,
    );
}

#[test]
fn equal_matrix_distinct_location_chains_keep_free_identity() {
    assert_incidence(
        &SHAPE.replace("Co 1001000 +5 0 +2 0", "Co 1001000 +5 2 +2 1"),
        1,
        3,
        0,
    );
}

#[test]
fn shared_location_chain_uses_endpoint_incidence() {
    assert_incidence(
        &SHAPE.replace("Co 1001000 +5 0 +2 0", "Co 1001000 +5 1 +2 1"),
        0,
        2,
        1,
    );
}

#[test]
fn repeated_free_endpoint_uses_each_charge_a_loss() {
    assert_incidence(
        &SHAPE.replace("Co 1001000 +5 0", "Co 1001000 +5 0 +5 0"),
        0,
        2,
        2,
    );
}

#[test]
fn a_free_vertex_states_that_its_point_stands_alone() {
    let decoded = decode(&SHAPE.replace("Co 1001000 +5 0", "Co 1001000 +3 0"));
    let geometry = &decoded.ir().geometry;
    let free = geometry
        .shells
        .iter()
        .flat_map(cadmpeg_ir::topology::Shell::free_vertices)
        .next()
        .expect("free vertex");
    let point = geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == *free)
        .and_then(|vertex| {
            geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
        })
        .expect("point of the free vertex");
    assert_eq!(
        point
            .source_object
            .as_ref()
            .and_then(|source| source.geometry_role),
        Some(cadmpeg_ir::SourceGeometryRole::Independent)
    );
}
