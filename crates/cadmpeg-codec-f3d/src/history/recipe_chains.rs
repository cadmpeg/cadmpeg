// SPDX-License-Identifier: Apache-2.0
//! The body that the Design links of a body recipe name together.

use cadmpeg_f3d_native::history_records::{AsmHistoricalBodyDesignLink, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use std::collections::{BTreeMap, BTreeSet};

/// A Design entity and the Design reference in it.
type Link<'a> = (&'a str, i64);

/// The fewest links that a recipe and a body must share at their front.
const LEAST_SHARED_FRONT: usize = 2;

fn links_of(last: &AsmHistoricalBodyDesignLink) -> Vec<Link<'_>> {
    last.earlier
        .iter()
        .map(|link| (link.design_id.as_str(), link.design_reference))
        .chain([(last.design_id.as_str(), last.design_reference)])
        .collect()
}

/// The links of a body beside those of `recipe`, where the body holds every link
/// of `recipe` in order.
fn further<'h>(links: &[Link<'h>], recipe: &[Link<'_>]) -> Option<BTreeSet<Link<'h>>> {
    let mut wanted = recipe.iter().peekable();
    let mut further = BTreeSet::new();
    for link in links {
        if wanted.peek().is_some_and(|next| **next == *link) {
            wanted.next();
        } else {
            further.insert(*link);
        }
    }
    wanted.peek().is_none().then_some(further)
}

/// The body of `history` that holds every link of `recipe` in order and adds
/// the least to them. Where no body holds them all, the body that shares the
/// longest front part with `recipe`.
pub(super) fn named_body(history: &AsmHistory, recipe: &[Link<'_>]) -> Option<i64> {
    let mut holders = BTreeMap::<i64, BTreeSet<Link<'_>>>::new();
    let mut fronts = BTreeMap::<i64, usize>::new();
    let mut first_links = BTreeSet::new();
    for state in history.states() {
        for last in &state.transition.as_ref()?.rows.body_design_links.set {
            let links = links_of(last);
            first_links.extend(links.first().copied());
            let shared = links
                .iter()
                .zip(recipe)
                .take_while(|(held, stored)| held == stored)
                .count();
            let front = fronts.entry(last.body).or_default();
            *front = shared.max(*front);
            if let Some(further) = further(&links, recipe) {
                let held = holders.entry(last.body).or_insert_with(|| further.clone());
                if further.len() < held.len() {
                    *held = further;
                }
            }
        }
    }
    if !holders.is_empty() {
        let least = holders.iter().find(|(body, further)| {
            holders.iter().all(|(other, others)| {
                other == *body || (further.len() < others.len() && further.is_subset(others))
            })
        });
        return least.map(|(body, _)| *body);
    }
    let longest = fronts.values().copied().max()?;
    // A recipe of several bodies stores the links of one body after the other.
    if longest < LEAST_SHARED_FRONT || first_links.contains(recipe.get(longest)?) {
        return None;
    }
    sole(fronts.iter().filter(|(_, front)| **front == longest)).map(|(body, _)| *body)
}

#[cfg(test)]
pub(super) mod tests;
