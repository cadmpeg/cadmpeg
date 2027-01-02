// SPDX-License-Identifier: Apache-2.0

use super::named_body;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyLink;

/// The bodies of one state, each with all its Design links.
pub(in crate::history) type Bodies<'a> = &'a [(i64, &'a [(&'a str, i64)])];

/// The history of the blob `source` with `states`, the newest first.
pub(in crate::history) fn history(source: &str, states: &[Bodies<'_>]) -> AsmHistory {
    let count = i64::try_from(states.len()).unwrap();
    crate::test_support::history::history(
        format!("f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-history#0"),
        0,
        None,
        false,
        (0..count)
            .zip(states)
            .map(|(position, bodies)| {
                let state_id = count - position;
                let state = AsmDeltaState {
                    id: format!(
                        "f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-delta-state#{state_id}"
                    ),
                    parent: "history".into(),
                    byte_offset: 0,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: (state_id > 1).then_some(state_id - 1),
                    node_index: state_id,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                };
                let topology = AsmHistoricalTopology {
                    bodies: bodies.iter().map(|&(body, _)| body).collect(),
                    body_design_links: bodies
                        .iter()
                        .map(|&(body, links)| {
                            let (&(design_id, design_reference), earlier) =
                                links.split_last().unwrap();
                            AsmHistoricalBodyDesignLink {
                                body,
                                design_id: design_id.into(),
                                design_reference,
                                length_assumed: false,
                                earlier: earlier
                                    .iter()
                                    .map(|&(design_id, design_reference)| DesignBodyLink {
                                        design_id: design_id.into(),
                                        design_reference,
                                    })
                                    .collect(),
                            }
                        })
                        .collect(),
                    ..AsmHistoricalTopology::default()
                };
                (state, Some(topology), Vec::new())
            })
            .collect(),
    )
}

const RECIPE: &[(&str, i64)] = &[("1001", 1), ("1002", 2), ("1003", 3)];

#[test]
fn the_body_that_holds_every_link_and_adds_the_least_is_named() {
    let first: &[_] = &[("1001", 1), ("1005", 5), ("1002", 2), ("1003", 3)];
    let second: &[_] = &[
        ("1001", 1),
        ("1005", 5),
        ("1002", 2),
        ("1003", 4),
        ("1003", 3),
    ];
    let piece = &second[..4];
    let named = |states: &[Bodies<'_>]| named_body(&history("b", states), RECIPE);
    assert_eq!(
        named(&[&[(5, first), (6, second)], &[(5, first), (6, piece)]]),
        Some(5)
    );
    assert_eq!(
        named(&[&[(5, piece), (6, second)], &[(5, piece), (6, piece)]]),
        Some(6)
    );
    let other: &[_] = &[("1001", 1), ("1002", 2), ("1006", 6), ("1003", 3)];
    assert_eq!(named(&[&[(5, first), (6, other)]]), None);
    assert_eq!(named(&[&[(5, first), (6, first)]]), None);
}

#[test]
fn a_body_takes_its_state_with_the_fewest_further_links() {
    let early: &[_] = &[("1001", 1), ("1002", 2), ("1003", 3)];
    let late: &[_] = &[("1001", 1), ("1002", 2), ("1003", 3), ("1007", 7)];
    let copy: &[_] = &[("1001", 1), ("1002", 2), ("1003", 3), ("1008", 8)];
    assert_eq!(
        named_body(
            &history("b", &[&[(5, late), (6, copy)], &[(5, early)]]),
            RECIPE
        ),
        Some(5)
    );
}

#[test]
fn the_longest_shared_front_names_a_body_that_an_edit_changed() {
    let edited: &[_] = &[("1001", 1), ("1002", 2), ("1009", 9)];
    let named = |bodies: Bodies<'_>| named_body(&history("b", &[bodies]), RECIPE);
    assert_eq!(
        named(&[(5, edited), (6, &[("1001", 1), ("1008", 8)])]),
        Some(5)
    );
    assert_eq!(named(&[(5, edited), (6, edited)]), None);
    assert_eq!(named(&[(5, &[("1001", 1), ("1008", 8)])]), None);
    assert_eq!(named(&[(5, &[("1003", 3), ("1002", 2)])]), None);
    assert_eq!(
        named(&[(5, edited), (6, &[("1003", 3), ("1008", 8)])]),
        None,
        "the link after the shared front begins another body"
    );
}
