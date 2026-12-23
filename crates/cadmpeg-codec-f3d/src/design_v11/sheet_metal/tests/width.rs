// SPDX-License-Identifier: Apache-2.0
//! The width that the edge wrappers of a flange state.

use super::*;

const MITER: &str = "the miter between adjacent walls";

fn located(value: u32) -> Located<u32> {
    Located { value, offset: 0 }
}

fn edge(group: u32, count: Option<Located<u32>>) -> DesignReferenceFlangeEdge {
    DesignReferenceFlangeEdge {
        group: Some(located(group)),
        wrapper_member_count: count,
        ..DesignReferenceFlangeEdge::default()
    }
}

fn document(edges: Vec<DesignReferenceFlangeEdge>, mitered: Option<bool>) -> Document {
    flange_document(DesignScopePayload::EdgeFlange(
        DesignEdgeFlangeScope::ReferenceFramed(DesignReferenceEdgeFlange {
            edges,
            mitered: mitered.map(|value| Located { value, offset: 21 }),
            ..DesignReferenceEdgeFlange::default()
        }),
    ))
}

#[test]
fn a_flange_whose_edges_have_full_edge_wrappers_states_the_full_width() {
    let stated = |edges, mitered| document(edges, mitered).stated();
    let key = cadmpeg_ir::codec_name!("f3d:mitered_corners");
    let one = stated(vec![edge(100, Some(located(1)))], Some(true));
    assert_eq!(flange(&one).width, Some(FlangeWidth::Full));
    assert!(!one.lost("the width") && !one.lost(MITER));
    assert!(!sheet(&one).native_options.contains_key(&key));
    for mitered in [false, true] {
        let edges = vec![edge(100, Some(located(1))), edge(110, Some(located(1)))];
        let two = stated(edges, Some(mitered));
        assert_eq!(flange(&two).width, Some(FlangeWidth::Full));
        assert_eq!(two.lost(MITER), mitered);
        assert_eq!(
            sheet(&two).native_options[&key],
            NativeOption::Bool(Dimension::Literal(mitered))
        );
    }
    for edges in [
        vec![edge(100, Some(located(1))), edge(110, None)],
        Vec::new(),
    ] {
        let unread = stated(edges, None);
        assert_eq!(flange(&unread).width, None);
        assert!(unread.lost("the width"));
    }
}

#[test]
fn a_flange_of_two_edges_without_a_read_miter_flag_charges_the_miter() {
    let key = cadmpeg_ir::codec_name!("f3d:mitered_corners");
    let edges = vec![edge(100, Some(located(1))), edge(110, Some(located(1)))];
    let two = document(edges, None).stated();
    assert_eq!(flange(&two).width, Some(FlangeWidth::Full));
    assert!(two.lost(MITER));
    assert!(!sheet(&two).native_options.contains_key(&key));
    let one = document(vec![edge(100, Some(located(1)))], None).stated();
    assert!(!one.lost(MITER));
}

#[test]
fn a_scope_that_owns_an_edge_width_does_not_state_the_full_width() {
    for (role, full) in [
        ("EdgeWidth", false),
        ("EdgeWidth_1", false),
        ("EdgeWidth_2", false),
        ("FlangeHeight", true),
    ] {
        let stated = document(vec![edge(100, Some(located(1)))], None)
            .parameter(
                role,
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(20.0)),
            )
            .stated();
        assert_eq!(flange(&stated).width, full.then_some(FlangeWidth::Full));
        assert_eq!(stated.lost("the width"), !full, "{role}");
    }
}
