// SPDX-License-Identifier: Apache-2.0
//! Shared `SolidCraft` implicit `BodyN` counter and body-maker tracking.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::is_decimal_digits;

/// Tracks `SolidCraft`'s implicit `BodyN` counter along an ordered timeline.
#[derive(Debug, Clone)]
pub(crate) struct BodyCounter<Id = u64> {
    makers: BTreeMap<String, Id>,
    reserved: BTreeSet<String>,
    last: u64,
    uncounted: bool,
}

impl<Id> Default for BodyCounter<Id> {
    fn default() -> Self {
        Self {
            makers: BTreeMap::new(),
            reserved: BTreeSet::new(),
            last: 0,
            uncounted: false,
        }
    }
}

impl<Id> BodyCounter<Id> {
    #[must_use]
    pub(crate) fn from_count(count: u64) -> Self {
        Self {
            makers: BTreeMap::new(),
            reserved: BTreeSet::new(),
            last: count,
            uncounted: false,
        }
    }

    pub(crate) fn reserve_names(&mut self, names: impl IntoIterator<Item = String>) {
        for name in names {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(number) = body_number(trimmed) {
                self.last = self.last.max(number);
            }
            self.reserved.insert(trimmed.to_owned());
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn last(&self) -> u64 {
        self.last
    }

    #[must_use]
    pub(crate) const fn is_uncounted(&self) -> bool {
        self.uncounted
    }

    #[cfg(test)]
    pub(crate) const fn makers(&self) -> &BTreeMap<String, Id> {
        &self.makers
    }

    #[must_use]
    pub(crate) fn preview_implicit(&self, count: usize) -> Option<Vec<String>> {
        if self.uncounted {
            return None;
        }
        let mut next = self.last;
        let mut names = Vec::new();
        while names.len() < count {
            next = next.checked_add(1)?;
            let name = format!("Body{next}");
            if !self.makers.contains_key(&name) && !self.reserved.contains(&name) {
                names.push(name);
            }
        }
        Some(names)
    }

    #[must_use]
    pub(crate) fn has_made(&self, name: &str) -> bool {
        self.makers.contains_key(name)
    }

    pub(crate) fn step_untracked(&mut self, allocates: bool) {
        self.uncounted |= allocates;
    }

    /// Registers explicit `body_names` emitted by a feature whose implicit
    /// body count is untracked (such as a pattern, mirror, or copy move).
    /// This never clears `uncounted` and never invents implicit `BodyN` names.
    pub(crate) fn step_explicit(
        &mut self,
        id: Option<Id>,
        explicit_names: impl IntoIterator<Item = String>,
    ) where
        Id: Clone,
    {
        let Some(id) = id else {
            return;
        };
        for name in explicit_names {
            self.register(name, id.clone());
        }
    }

    fn register(&mut self, name: String, id: Id) -> bool {
        if self.makers.contains_key(&name) {
            return false;
        }
        if let Some(number) = body_number(&name) {
            self.last = self.last.max(number);
        }
        self.makers.insert(name, id);
        true
    }
}

fn body_number(name: &str) -> Option<u64> {
    name.strip_prefix("Body")
        .filter(|rest| is_decimal_digits(rest))
        .and_then(|rest| rest.parse::<u64>().ok())
}

impl<Id: PartialEq> BodyCounter<Id> {
    #[must_use]
    pub(crate) fn is_maker(&self, id: &Id) -> bool {
        self.makers.values().any(|maker| maker == id)
    }

    #[must_use]
    pub(crate) fn sole_maker(&self, name: &str) -> Option<&Id> {
        let id = self.makers.get(name)?;
        (self.makers.values().filter(|maker| *maker == id).count() == 1).then_some(id)
    }

    pub(crate) fn step_pattern<'a>(
        &mut self,
        targets_bodies: bool,
        seed_ids: impl IntoIterator<Item = &'a Id>,
    ) where
        Id: 'a,
    {
        self.uncounted |= targets_bodies || seed_ids.into_iter().any(|seed| self.is_maker(seed));
    }
}

impl<Id: Clone> BodyCounter<Id> {
    pub(crate) fn step_maker(
        &mut self,
        id: Option<Id>,
        explicit_names: impl IntoIterator<Item = String>,
        is_import: bool,
    ) -> Vec<String> {
        let Some(id) = id else {
            self.uncounted = true;
            return Vec::new();
        };
        if is_import {
            let names: Vec<String> = explicit_names.into_iter().collect();
            if names.is_empty() {
                self.uncounted = true;
                return Vec::new();
            }
            return names
                .into_iter()
                .filter(|name| self.register(name.clone(), id.clone()))
                .collect();
        }
        if let Some(name) = explicit_names.into_iter().next() {
            if self.register(name.clone(), id.clone()) {
                return vec![name];
            }
        }
        if self.uncounted {
            return Vec::new();
        }
        loop {
            let Some(next) = self.last.checked_add(1) else {
                self.uncounted = true;
                return Vec::new();
            };
            self.last = next;
            let name = format!("Body{}", self.last);
            if !self.makers.contains_key(&name) && !self.reserved.contains(&name) {
                self.makers.insert(name.clone(), id);
                return vec![name];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_handles_explicit_names_and_invalidation() {
        let mut counter = BodyCounter::<u64>::default();
        assert_eq!(
            counter.step_maker(Some(2), ["Plate".to_owned()], false),
            ["Plate"]
        );
        assert_eq!(counter.last(), 0);
        assert_eq!(
            counter.step_maker(Some(3), std::iter::empty(), false),
            ["Body1"]
        );
        assert_eq!(
            counter.step_maker(Some(4), ["Body5".to_owned()], false),
            ["Body5"]
        );
        assert_eq!(
            counter.preview_implicit(2),
            Some(vec!["Body6".into(), "Body7".into()])
        );
        assert_eq!(counter.last(), 5);

        counter.step_untracked(false);
        assert!(!counter.is_uncounted());
        counter.step_untracked(true);
        assert!(counter.is_uncounted());
        assert!(counter
            .step_maker(Some(5), std::iter::empty(), false)
            .is_empty());
        assert_eq!(counter.preview_implicit(1), None);
    }

    #[test]
    fn pattern_invalidates_only_for_a_body_or_a_maker_seed() {
        let mut counter = BodyCounter::<u64>::default();
        counter.step_maker(Some(1), std::iter::empty(), false);
        counter.step_pattern(false, &[99]);
        assert!(!counter.is_uncounted());
        let mut by_body = counter.clone();
        by_body.step_pattern(true, &[]);
        assert!(by_body.is_uncounted());
        counter.step_pattern(false, &[1]);
        assert!(counter.is_uncounted());
    }

    #[test]
    fn reserved_names_skip_implicit_allocation_without_blocking_explicit() {
        let mut counter = BodyCounter::<u64>::default();
        counter.reserve_names(["Body1".to_owned(), "Body3".to_owned(), "  ".to_owned()]);
        assert_eq!(counter.last(), 3);
        assert_eq!(
            counter.preview_implicit(2),
            Some(vec!["Body4".into(), "Body5".into()])
        );
        assert_eq!(
            counter.step_maker(Some(1), ["Body1".to_owned()], false),
            ["Body1"]
        );
        assert_eq!(counter.sole_maker("Body1"), Some(&1));
        assert_eq!(
            counter.step_maker(Some(2), std::iter::empty(), false),
            ["Body4"]
        );
    }
}
