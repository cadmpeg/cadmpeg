// SPDX-License-Identifier: Apache-2.0

use super::{complete, complete_within, Matching};
use crate::decode::WorkBudget;

fn found(choices: &[Vec<i64>]) -> Option<Matching<i64>> {
    complete(choices.len(), |item| choices[item].iter().copied())
}

fn only(choices: &[Vec<i64>]) -> Option<Vec<i64>> {
    found(choices)
        .filter(|matching| matching.is_only(|item| choices[item].iter().copied()))
        .map(Matching::into_partners)
}

/// Each way to give the items distinct partners, by trial of all of them.
fn all(choices: &[Vec<i64>], taken: &mut Vec<i64>, ways: &mut Vec<Vec<i64>>) {
    let Some(partners) = choices.get(taken.len()) else {
        ways.push(taken.clone());
        return;
    };
    for &partner in partners {
        if !taken.contains(&partner) {
            taken.push(partner);
            all(choices, taken, ways);
            taken.pop();
        }
    }
}

#[test]
fn an_item_passes_its_partner_on() {
    assert_eq!(
        found(&[vec![10, 11], vec![10]]).unwrap().into_partners(),
        [11, 10]
    );
}

#[test]
fn two_items_do_not_share_their_one_partner() {
    assert_eq!(found(&[vec![10], vec![10]]), None);
    assert_eq!(found(&[vec![10], vec![]]), None);
}

#[test]
fn no_items_have_the_empty_matching() {
    assert!(found(&[]).unwrap().into_partners().is_empty());
}

#[test]
fn the_search_ends_when_the_charge_refuses() {
    let search = |limit| {
        let work = WorkBudget::new(limit);
        complete_within(1, |_| [10], || work.charge().then_some(()).ok_or(()))
    };
    assert_eq!(search(0), Err(()));
    assert!(search(1).unwrap().is_some());
}

#[test]
fn one_free_partner_or_one_ring_is_another_matching() {
    assert_eq!(only(&[vec![10, 11]]), None);
    assert_eq!(only(&[vec![10, 11], vec![10, 11]]), None);
    assert_eq!(only(&[vec![10, 10], vec![10, 11]]), Some(vec![10, 11]));
}

#[test]
fn every_small_choice_agrees_with_a_trial_of_all_ways() {
    // Four items, and for each the subset of five partners that three bits
    // and the item number select.
    for code in 0..4096_usize {
        let choices = (0..4)
            .map(|item| {
                let bits = code >> (3 * item) & 7;
                (0..3)
                    .filter(|bit| bits >> bit & 1 == 1)
                    .map(|bit| i64::from((item + 2 * bit) % 5))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut ways = Vec::new();
        all(&choices, &mut Vec::new(), &mut ways);
        match found(&choices) {
            Some(matching) => {
                let possible = matching.possible(|item| choices[item].iter().copied());
                for (item, partners) in choices.iter().enumerate() {
                    let mut taken = partners.clone();
                    taken.retain(|partner| ways.iter().any(|way| way[item] == *partner));
                    assert_eq!(possible[item], taken, "{choices:?}");
                }
                assert!(ways.contains(&matching.into_partners()), "{choices:?}");
            }
            None => assert!(ways.is_empty(), "{choices:?}"),
        }
        let single = if let [way] = ways.as_slice() {
            Some(way.clone())
        } else {
            None
        };
        assert_eq!(only(&choices), single, "{choices:?}");
    }
}

#[test]
fn a_long_chain_of_exchanges_needs_no_recursion() {
    // Item `n` can take partners `n` and `n + 1`, and the last item only 0.
    let count = 20_000_i64;
    let mut choices = (0..count)
        .map(|item| vec![item, item + 1])
        .collect::<Vec<_>>();
    choices.push(vec![0]);
    let partners = only(&choices).unwrap();
    assert_eq!(partners[0], 1);
    assert_eq!(partners[choices.len() - 1], 0);
}
