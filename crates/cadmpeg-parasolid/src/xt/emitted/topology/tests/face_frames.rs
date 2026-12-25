// SPDX-License-Identifier: Apache-2.0

use super::super::LAYOUT;

#[test]
fn compact_layouts_retain_node_id_offset_for_every_identified_family() {
    for layout in [
        LAYOUT.face_bare,
        LAYOUT.face_tripled,
        LAYOUT.edge_bare,
        LAYOUT.edge_tripled,
        LAYOUT.loop_bare,
        LAYOUT.loop_tripled,
        LAYOUT.vertex_bare,
        LAYOUT.vertex_tripled,
        LAYOUT.point_bare,
        LAYOUT.point_tripled,
    ] {
        assert_eq!(layout.node_id, 2);
    }
    assert_eq!(LAYOUT.fin_bare.node_id, 0);
    assert_eq!(LAYOUT.fin_tripled.node_id, 0);
}
