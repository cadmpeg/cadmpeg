// SPDX-License-Identifier: Apache-2.0
//! Edges whose stored ends name features that the part does not hold any more, or later ones.

use cadmpeg_ir::design::names::TopoName;

use super::*;

/// An edge keeps its two faces and the end that has a name. The face of a side
/// has no replacement, so an edge without the feature of a side has no name.
#[test]
fn an_edge_leaves_out_an_end_of_a_feature_that_is_gone() {
    let face = |number: u32, end: u32| vec![74, number, 7, 0, end];
    let ends = |edge: [u32; 4]| {
        let lists = edge.iter().zip(0..).map(|(number, end)| face(*number, end));
        let stored = Stored {
            mirror: Some(WalkedEntity::Edge(lists.collect())),
            ..Stored::default()
        };
        let mut named = None;
        pattern("moMirrorSolid_c", &[], stored, |pattern, _, _| {
            let PatternLayout::Mirror(layout) = &pattern.layout else {
                panic!("the layout is a mirror");
            };
            let Some(InputReference::Picks(reference)) = &layout.plane.inputs[0].reference else {
                panic!("a picked reference");
            };
            if let Picks::Named(picks) = &reference.picks {
                let PickTarget::Entity(TopoName::Bounded { ends, .. }) =
                    &picks.as_slice()[0].target
                else {
                    panic!("an edge");
                };
                named = Some(ends.len());
            }
        });
        named
    };
    assert_eq!(ends([8, 8, 8, 8]), Some(2));
    assert_eq!(ends([8, 8, 999, 8]), Some(1));
    assert_eq!(ends([8, 999, 8, 8]), None);
    // The pattern has the number 30: an end that it makes does not exist where it starts.
    assert_eq!(ends([8, 8, 30, 8]), Some(1));
    assert_eq!(ends([8, 30, 8, 8]), None);
}
