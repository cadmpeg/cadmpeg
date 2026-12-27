// SPDX-License-Identifier: Apache-2.0
use super::{ArenaChains, Chain, ChainWalk, StateLink};
use crate::design::evaluation::{Evaluation, StateBase};
use crate::validate::design::fixture::{document, id};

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

fn evaluations(bases: &[(&str, Option<&str>)]) -> Vec<Evaluation> {
    let stored = document().design.evaluations.swap_remove(0);
    let evaluation = |&(key, base): &(&str, Option<&str>)| {
        let mut evaluation = stored.clone();
        evaluation.id = id("evaluation", key);
        evaluation.content.as_mut().unwrap().base = base.map_or(StateBase::Empty, |base| {
            StateBase::Evaluation(id("evaluation", base))
        });
        evaluation
    };
    bases.iter().map(evaluation).collect()
}

#[test]
fn a_base_names_the_first_state_of_an_id() {
    let states = evaluations(&[
        ("top", Some("middle")),
        ("middle", Some("bottom")),
        ("bottom", None),
        ("middle", None),
    ]);
    let chains = ArenaChains::of_evaluations(&states);
    assert_eq!(chains.place("test:design:evaluation#middle"), Some(1));
    assert_eq!(chains.place("test:design:evaluation#absent"), None);
    assert_eq!(
        [0, 1, 2, 3].map(|at| chains.base(at)),
        [Some(1), Some(2), None, None]
    );
    assert_eq!(chains.path(0), Some(vec![0, 1, 2]));
    let order = chains.bases_first();
    let place = |state| order.iter().position(|at| *at == state);
    assert_eq!(order.len(), states.len());
    assert!(place(2) < place(1) && place(1) < place(0));
}

#[test]
fn a_repeated_state_that_leads_to_its_own_id_has_no_base() {
    let states = evaluations(&[("a", None), ("b", Some("a")), ("a", Some("b"))]);
    let chains = ArenaChains::of_evaluations(&states);
    assert_eq!(chains.base(1), Some(0));
    assert_eq!(chains.base(2), None);
}

#[test]
fn bases_that_return_to_themselves_have_no_path() {
    let states = evaluations(&[("a", Some("b")), ("b", Some("a")), ("c", Some("a"))]);
    let chains = ArenaChains::of_evaluations(&states);
    assert_eq!([0, 1, 2].map(|at| chains.path(at)), [None, None, None]);
}
