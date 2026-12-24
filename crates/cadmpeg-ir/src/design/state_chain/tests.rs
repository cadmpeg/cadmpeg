// SPDX-License-Identifier: Apache-2.0
use super::{Chain, ChainWalk, StateLink};

fn chains(links: &[StateLink]) -> Vec<Chain> {
    let mut walk = ChainWalk::new(links);
    (0..links.len())
        .map(|start| walk.chain(start, |at| links[at]))
        .collect()
}

fn depths(links: &[StateLink]) -> Vec<u64> {
    chains(links).iter().map(|chain| chain.depth).collect()
}

#[test]
fn a_chain_counts_its_states_with_content_and_the_depth_below_it() {
    use StateLink::{Below, Unstored, Within};
    assert_eq!(
        depths(&[Within(1), Within(2), Below(0), Within(4), Below(7)]),
        [3, 2, 1, 9, 8]
    );
    assert_eq!(depths(&[Within(1), Unstored]), [1, 0]);
}

#[test]
fn a_chain_into_a_cycle_counts_each_state_of_the_cycle_once() {
    use StateLink::Within;
    let links = [Within(1), Within(2), Within(3), Within(1)];
    assert_eq!(depths(&links), [4, 3, 3, 3]);
    for (at, chain) in chains(&links).into_iter().enumerate() {
        assert!(chain.returns);
        assert_eq!(chain.last, at.max(1));
    }
    let own = chains(&[Within(0)]);
    assert_eq!((own[0].depth, own[0].last, own[0].returns), (1, 0, true));
}

#[test]
fn a_long_chain_is_walked_without_recursion_and_asks_each_state_once() {
    let count = 100_000;
    let mut asked = 0;
    let mut walk = ChainWalk::new(&vec![(); count]);
    let mut link = |at: usize| {
        asked += 1;
        if at + 1 == count {
            StateLink::Below(0)
        } else {
            StateLink::Within(at + 1)
        }
    };
    assert_eq!(walk.chain(count / 2, &mut link).depth, 50_000);
    assert_eq!(walk.chain(0, &mut link).depth, 100_000);
    assert_eq!(asked, count);
}
