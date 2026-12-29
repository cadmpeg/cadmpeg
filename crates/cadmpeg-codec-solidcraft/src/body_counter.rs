// SPDX-License-Identifier: Apache-2.0
//! Shared `SolidCraft` implicit `BodyN` counter and body-maker tracking.

use std::collections::BTreeMap;

use cadmpeg_core::text::is_decimal_digits;

/// Tracks `SolidCraft`'s implicit `BodyN` counter along an ordered timeline.
#[derive(Debug, Clone)]
pub(crate) struct BodyCounter<Id = u64> {
    makers: BTreeMap<String, Id>,
    last: u64,
    uncounted: bool,
}

impl<Id> Default for BodyCounter<Id> {
    fn default() -> Self {
        Self {
            makers: BTreeMap::new(),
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
            last: count,
            uncounted: false,
        }
    }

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
        let mut names = Vec::with_capacity(count);
        while names.len() < count {
            next += 1;
            let name = format!("Body{next}");
            if !self.makers.contains_key(&name) {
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
        if let Some(number) = name
            .strip_prefix("Body")
            .filter(|rest| is_decimal_digits(rest))
            .and_then(|rest| rest.parse::<u64>().ok())
        {
            self.last = self.last.max(number);
        }
        self.makers.insert(name, id);
        true
    }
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
            self.last += 1;
            let name = format!("Body{}", self.last);
            if !self.makers.contains_key(&name) {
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
}
