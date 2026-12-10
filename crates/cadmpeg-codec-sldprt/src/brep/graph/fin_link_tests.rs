// SPDX-License-Identifier: Apache-2.0
//! FIN-link ring walks (spec §4.2, open item BC-10).

use crate::test_support::parasolid::{doubly_linked_triangle_body, triangle_body};

fn decode(body: &[u8]) -> super::Brep {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    super::decode_body(&ctx, body, &cadmpeg_ir::stream_name!("fin-links"), false)
        .expect("triangle decodes")
}

/// Sets the forward link, `refs[2]`, of FIN `attr`.
fn set_forward_link(body: &mut [u8], attr: u8, forward: u16) {
    let at = body
        .windows(4)
        .position(|window| window == [0x00, 0x11, 0x00, attr])
        .expect("synthetic triangle FIN");
    body[at + 8..at + 10].copy_from_slice(&forward.to_be_bytes());
}

/// The FIN attributes of the first loop, in ring order.
fn ring_fins(decoded: &super::Brep) -> Vec<String> {
    decoded.loops[0]
        .coedges()
        .iter()
        .map(|id| id.as_str().rsplit('#').next().unwrap().to_owned())
        .collect()
}

/// The start and end vertex-use attributes of edge 40.
fn first_edge_ends(decoded: &super::Brep) -> [String; 2] {
    let edge = decoded
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("#40"))
        .expect("first triangle edge");
    let ends = edge.ends.as_ref().unwrap();
    [&ends.start, &ends.end].map(|id| id.as_str().rsplit('#').next().unwrap().to_owned())
}

/// FIN 30 of a singly linked triangle names FIN 31 as its forward link, and
/// FIN 31 does not name it back. The backward links close the ring, and the
/// other FINs store no forward link, so the loop is not forward linked.
#[test]
fn an_unpaired_forward_link_keeps_the_backward_ring() {
    let mut body = triangle_body();
    set_forward_link(&mut body, 30, 31);
    let decoded = decode(&body);
    assert_eq!(decoded.loops.len(), 1);
    assert_eq!(ring_fins(&decoded), ["30", "31", "32"]);
    assert_eq!(first_edge_ends(&decoded), ["50", "51"]);
    assert!(!decoded.faces[0].loops.is_partial());
    assert_eq!(decoded.stats.unpaired_fin_link_loops, 1);
}

/// Every FIN of a doubly linked triangle stores a forward link, and the
/// forward link of FIN 30 names FIN 32, whose backward link names FIN 31.
/// The loop stays forward linked, so its ring and edge directions are those
/// of the reciprocal triangle.
#[test]
fn an_unpaired_forward_link_among_forward_links_keeps_the_forward_ring() {
    let mut body = doubly_linked_triangle_body();
    set_forward_link(&mut body, 30, 32);
    let decoded = decode(&body);
    assert_eq!(decoded.loops.len(), 1);
    assert_eq!(ring_fins(&decoded), ["30", "31", "32"]);
    assert_eq!(first_edge_ends(&decoded), ["50", "51"]);
    assert!(!decoded.faces[0].loops.is_partial());
    assert_eq!(decoded.stats.unpaired_fin_link_loops, 1);
}

#[test]
fn a_reciprocal_ring_has_no_unpaired_forward_link() {
    let decoded = decode(&doubly_linked_triangle_body());
    assert_eq!(ring_fins(&decoded), ["30", "31", "32"]);
    assert_eq!(decoded.stats.unpaired_fin_link_loops, 0);
}
