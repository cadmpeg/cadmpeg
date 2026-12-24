// SPDX-License-Identifier: Apache-2.0
use super::parse_cage;
use cadmpeg_ir::subd::{SubdEdgeTag, SubdVertexTag};

/// Two quads that share edge 0, from vertex 1 to vertex 4. The `ec` records
/// name the six boundary edges.
const TWO_QUADS: &str = "degree 3\n\
cap-type G1CAPS\n\
star-smoothness 0\n\
units 1 meters\n\
end-conditions SUBD_CREASES\n\
star-knot-rule NURCCS\n\
f 2 0\nf 8 0\n\
e 0 1\ne 2 1\ne 4 1\ne 6 1\ne 8 1\ne 10 1\ne 12 1\n\
v 3 NORTH\nv 1 NORTH\nv 8 NORTH\nv 4 NORTH\nv 0 NORTH\nv 10 NORTH\n\
l 4 2 1 4 0 0 0\nl 8 12 0 1 1 0 0\n\
l 0 6 3 1 0 1 0\nl 7 9 2 0 -1 1 2\n\
l 6 0 5 3 0 2 0\nl 13 7 4 4 -1 2 1\n\
l 2 4 7 0 0 3 0\nl 5 3 6 3 -1 3 2\n\
l 10 1 9 2 1 4 0\nl 3 11 8 1 -1 4 1\n\
l 12 8 11 5 1 5 0\nl 9 13 10 2 -1 5 2\n\
l 1 10 13 4 1 6 0\nl 11 5 12 5 -1 6 2\n\
ec 1 0\nec 2 0\nec 3 0\nec 4 0\nec 5 0\nec 6 0\n\
0g 0 0 0 1\n0g 1 0 0 1\n0g 2 0 0 1\n0g 0 1 0 1\n0g 1 1 0 1\n0g 2 1 0 1\n";

fn parse(topology: &str, lists: &str) -> super::super::ParsedCage {
    parse_cage(format!("#TS0200\n{topology}{lists}").as_bytes()).expect("two-quad cage")
}

fn creased(parsed: &super::super::ParsedCage) -> Vec<usize> {
    let edges = parsed.surface.cage.edges().iter().enumerate();
    edges
        .filter(|(_, edge)| edge.tag == SubdEdgeTag::Crease)
        .map(|(index, _)| index)
        .collect()
}

fn vertex_tags(parsed: &super::super::ParsedCage) -> Vec<SubdVertexTag> {
    let vertices = parsed.surface.cage.vertices().iter();
    vertices.map(|vertex| vertex.tag).collect()
}

#[test]
fn the_edge_list_creases_an_edge_that_no_ec_record_names() {
    let smooth = parse(TWO_QUADS, "100edges 1 2 3 4 5 6\n100verts\n");
    assert_eq!(creased(&smooth), [1, 2, 3, 4, 5, 6]);
    assert_eq!(vertex_tags(&smooth), [SubdVertexTag::Crease; 6]);

    let sharp = parse(TWO_QUADS, "100edges 0 1 2 3 4 5 6\n100verts\n");
    assert_eq!(creased(&sharp), [0, 1, 2, 3, 4, 5, 6]);
    let mut expected = [SubdVertexTag::Crease; 6];
    expected[1] = SubdVertexTag::Corner;
    expected[4] = SubdVertexTag::Corner;
    assert_eq!(vertex_tags(&sharp), expected);
    assert_eq!(sharp.assumed_crease_edges, 0);
}

#[test]
fn a_deleted_edge_slot_shifts_the_listed_edges_with_the_cage() {
    let topology = TWO_QUADS.replace("e 0 1\n", "e\ne 0 1\n").replace(
        "ec 1 0\nec 2 0\nec 3 0\nec 4 0\nec 5 0\nec 6 0\n",
        "ec 2 0\nec 3 0\nec 4 0\nec 5 0\nec 6 0\nec 7 0\n",
    );
    let parsed = parse(&topology, "100edges 1\n");
    assert_eq!(creased(&parsed), [0, 1, 2, 3, 4, 5, 6]);
    let deleted = format!("#TS0200\n{topology}100edges 0\n");
    assert!(parse_cage(deleted.as_bytes()).is_err());
}

#[test]
fn the_vertex_list_makes_a_vertex_of_two_creases_a_corner() {
    let parsed = parse(TWO_QUADS, "100edges 1 2 3 4 5 6\n100verts 0 2 3 5\n");
    let mut expected = [SubdVertexTag::Corner; 6];
    expected[1] = SubdVertexTag::Crease;
    expected[4] = SubdVertexTag::Crease;
    assert_eq!(vertex_tags(&parsed), expected);
    assert_eq!(parsed.assumed_corner_vertices, 0);
}

#[test]
fn a_listed_vertex_with_fewer_than_two_creases_is_an_assumed_corner() {
    let topology = TWO_QUADS.replace("ec 1 0\nec 2 0\nec 3 0\n", "ec 2 0\n");
    let parsed = parse(&topology, "100verts 0 2\n");
    assert_eq!(vertex_tags(&parsed)[0], SubdVertexTag::Corner);
    assert_eq!(parsed.assumed_corner_vertices, 1);
}

#[test]
fn lists_under_other_end_conditions_are_assumed() {
    let topology = TWO_QUADS.replace("SUBD_CREASES", "MULTIPLE_KNOTS");
    let parsed = parse(&topology, "100edges 0 1\n100verts 0\n");
    assert_eq!(creased(&parsed), [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(parsed.assumed_crease_edges, 1);
    assert_eq!(parsed.assumed_corner_vertices, 1);
}
