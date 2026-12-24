// SPDX-License-Identifier: Apache-2.0
//! The selection spellings of §5.8.
//!
//! The explicit items of one list under one propagation are one `Explicit`
//! term, and a rule whose only term is `Explicit`, with no propagation and no
//! exclusions, is `Named` (D43).

use crate::design::selection::{
    Keyed, MemberOrder, Members, Picked, Picks, RuleTerm, SelectionRule,
};
use std::collections::BTreeMap;

/// Puts a selection's picks into their one spelling.
pub(super) fn normalize<O: MemberOrder>(picks: &mut Picks<O>) {
    let Picks::Rule {
        terms,
        excluded,
        resolved,
    } = picks
    else {
        return;
    };
    merge_explicit_terms(terms);
    let [only] = terms.as_slice() else {
        return;
    };
    if !matches!(only.rule, SelectionRule::Explicit)
        || only.propagation.is_some()
        || !excluded.is_empty()
    {
        return;
    }
    let named = match resolved {
        None => Members::new(only.seeds.as_slice().to_vec()).ok(),
        Some(cached) => with_cache(only.seeds.as_slice(), cached.as_slice()),
    };
    if let Some(named) = named {
        *picks = Picks::Named(named);
    }
}

/// The seeds of an explicit rule with what its cached result states of each:
/// the cache lists the seeds, so each cached pick adds its witness and its
/// resolved entities where the seed states none. `None` where the cache
/// lists other picks, or states a witness or resolved entities that differ
/// from the seed's, which no list of picks can hold both of.
fn with_cache<O: MemberOrder>(seeds: &[Picked], cached: &[Picked]) -> Option<Members<Picked, O>> {
    if seeds.len() != cached.len() {
        return None;
    }
    let mut named = Vec::with_capacity(seeds.len());
    for (seed, cached) in seeds.iter().zip(cached) {
        if seed.key() != cached.key()
            || seed.domain != cached.domain
            || differ(seed.witness.as_ref(), cached.witness.as_ref())
            || differ(seed.resolved.as_ref(), cached.resolved.as_ref())
            || differ(seed.resolution.as_ref(), cached.resolution.as_ref())
        {
            return None;
        }
        named.push(Picked {
            witness: seed.witness.as_ref().or(cached.witness.as_ref()).cloned(),
            resolved: seed.resolved.as_ref().or(cached.resolved.as_ref()).cloned(),
            resolution: seed
                .resolution
                .as_ref()
                .or(cached.resolution.as_ref())
                .cloned(),
            ..seed.clone()
        });
    }
    Members::new(named).ok()
}

/// Whether two optional statements of one fact both state it, differently.
fn differ<T: PartialEq>(seed: Option<&T>, cached: Option<&T>) -> bool {
    matches!((seed, cached), (Some(seed), Some(cached)) if seed != cached)
}

/// Unites `Explicit` terms of equal propagation into the first of them. An
/// unordered selection unites every such pair; an ordered one, whose result
/// lists each term's result in turn, only neighbours, and only where their
/// seeds share no pick, so its result keeps its order.
fn merge_explicit_terms<O: MemberOrder>(terms: &mut Vec<RuleTerm<O>>) {
    if terms.len() < 2 {
        return;
    }
    let mut removed = vec![false; terms.len()];
    for at in 0..terms.len() {
        if removed[at] || !matches!(terms[at].rule, SelectionRule::Explicit) {
            continue;
        }
        let first = &terms[at];
        let mut seen: BTreeMap<_, _> = first
            .seeds
            .as_slice()
            .iter()
            .map(|pick| (pick.key(), pick))
            .collect();
        let mut added = Vec::new();
        let mut taken = Vec::new();
        for next in at + 1..terms.len() {
            if removed[next] {
                continue;
            }
            let term = &terms[next];
            if !matches!(term.rule, SelectionRule::Explicit)
                || first.propagation != term.propagation
                || term.seeds.as_slice().iter().any(|pick| {
                    seen.get(&pick.key())
                        .is_some_and(|prior| !O::SORTED || *prior != pick)
                })
            {
                if !O::SORTED {
                    break;
                }
                continue;
            }
            for pick in term.seeds.as_slice() {
                if seen.insert(pick.key(), pick).is_none() {
                    added.push(pick.clone());
                }
            }
            taken.push(next);
        }
        if !added.is_empty() {
            let mut seeds = first.seeds.as_slice().to_vec();
            seeds.extend(added);
            let Ok(merged) = Members::new(seeds) else {
                continue;
            };
            terms[at].seeds = merged;
        }
        for next in taken {
            removed[next] = true;
        }
    }
    let mut flags = removed.into_iter();
    terms.retain(|_| !flags.next().unwrap_or(false));
}
