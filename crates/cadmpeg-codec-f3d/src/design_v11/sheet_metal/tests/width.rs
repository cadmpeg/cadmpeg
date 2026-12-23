// SPDX-License-Identifier: Apache-2.0
//! The width that the edge wrappers of a flange state.

use super::*;

const MITER: &str = "the miter between adjacent walls";

#[test]
fn a_flange_whose_edges_have_full_edge_wrappers_states_the_full_width() {
    let located = |value| Some(Located { value, offset: 0 });
    let edge = |group, count| DesignReferenceFlangeEdge {
        group: located(group),
        wrapper_member_count: count,
        ..DesignReferenceFlangeEdge::default()
    };
    let stated = |edges, mitered: Option<bool>| {
        flange_document(DesignScopePayload::EdgeFlange(
            DesignEdgeFlangeScope::ReferenceFramed(DesignReferenceEdgeFlange {
                edges,
                mitered: mitered.map(|value| Located { value, offset: 21 }),
                ..DesignReferenceEdgeFlange::default()
            }),
        ))
        .stated()
    };
    let key = cadmpeg_ir::codec_name!("f3d:mitered_corners");
    let one = stated(vec![edge(100, located(1))], Some(true));
    assert_eq!(flange(&one).width, Some(FlangeWidth::Full));
    assert!(!one.lost("the width") && !one.lost(MITER));
    assert!(!sheet(&one).native_options.contains_key(&key));
    for mitered in [false, true] {
        let edges = vec![edge(100, located(1)), edge(110, located(1))];
        let two = stated(edges, Some(mitered));
        assert_eq!(flange(&two).width, Some(FlangeWidth::Full));
        assert_eq!(two.lost(MITER), mitered);
        assert_eq!(
            sheet(&two).native_options[&key],
            NativeOption::Bool(Dimension::Literal(mitered))
        );
    }
    for edges in [vec![edge(100, located(1)), edge(110, None)], Vec::new()] {
        let unread = stated(edges, None);
        assert_eq!(flange(&unread).width, None);
        assert!(unread.lost("the width"));
    }
}
