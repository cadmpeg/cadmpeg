// SPDX-License-Identifier: Apache-2.0
//! Shared SolidCraft implicit `BodyN` counter and body-maker tracking.

use std::collections::BTreeMap;

use cadmpeg_core::text::is_decimal_digits;

/// Tracks SolidCraft's implicit `BodyN` naming counter along an ordered
/// timeline.
///
/// A suppressed feature never advances or invalidates the counter. An
/// unsuppressed body-creating feature records explicit names (raising the
/// counter for any explicit `BodyN`) or allocates the next unused `BodyN`
/// while implicit counting remains valid. An unsuppressed unnamed import,
/// body split, copy move, or pattern/mirror over bodies or body-creating
/// features invalidates subsequent implicit `BodyN` counting.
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
    /// Creates a counter already advanced past `Body1..=Body{count}`.
    #[must_use]
    pub(crate) fn from_count(count: u64) -> Self {
        Self {
            makers: BTreeMap::new(),
            last: count,
            uncounted: false,
        }
    }

    /// The highest `BodyN` number allocated or observed so far.
    #[must_use]
    pub(crate) const fn last(&self) -> u64 {
        self.last
    }

    /// Whether an earlier unsuppressed feature allocated untracked bodies,
    /// invalidating subsequent implicit `BodyN` counting.
    #[must_use]
    pub(crate) const fn is_uncounted(&self) -> bool {
        self.uncounted
    }

    /// The map from body name to creating feature identifier.
    #[must_use]
    pub(crate) const fn makers(&self) -> &BTreeMap<String, Id> {
        &self.makers
    }

    /// Previews the next `count` implicit `BodyN` names without advancing the
    /// counter, returning `None` when counting is invalidated.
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

    /// Allocates and returns the next unused implicit `BodyN` name, or `None`
    /// when counting is invalidated.
    pub(crate) fn next_implicit(&mut self) -> Option<String> {
        if self.uncounted {
            return None;
        }
        loop {
            self.last += 1;
            let name = format!("Body{}", self.last);
            if !self.makers.contains_key(&name) {
                return Some(name);
            }
        }
    }

    /// Records a `split_body` feature.
    pub(crate) fn step_split_body(&mut self, suppressed: bool) {
        if !suppressed {
            self.uncounted = true;
        }
    }

    /// Records a `move` feature; copy mode invalidates implicit body counting.
    pub(crate) fn step_move(&mut self, suppressed: bool, copy: bool) {
        if !suppressed && copy {
            self.uncounted = true;
        }
    }

    fn register(&mut self, name: String, id: Id) -> bool {
        if self.makers.contains_key(&name) {
            return false;
        }
        if let Some(number) = counted_body_number(&name) {
            self.last = self.last.max(number);
        }
        self.makers.insert(name, id);
        true
    }
}

impl<Id: PartialEq> BodyCounter<Id> {
    /// Whether `id` created at least one recorded body earlier in the timeline.
    #[must_use]
    pub(crate) fn is_maker(&self, id: &Id) -> bool {
        self.makers.values().any(|maker| maker == id)
    }

    /// The feature whose sole recorded output is `name`.
    #[must_use]
    pub(crate) fn sole_maker(&self, name: &str) -> Option<&Id> {
        let id = self.makers.get(name)?;
        let alone = self.makers.values().filter(|maker| *maker == id).count() == 1;
        alone.then_some(id)
    }

    /// Records a `pattern` or `mirror` feature, returning whether it
    /// invalidated implicit body counting.
    pub(crate) fn step_pattern<'a>(
        &mut self,
        suppressed: bool,
        targets_bodies: bool,
        seed_ids: impl IntoIterator<Item = &'a Id>,
    ) -> bool
    where
        Id: 'a,
    {
        if suppressed {
            return false;
        }
        let invalidates = targets_bodies || seed_ids.into_iter().any(|seed| self.is_maker(seed));
        if invalidates {
            self.uncounted = true;
        }
        invalidates
    }
}

impl<Id: Clone> BodyCounter<Id> {
    /// Records a body-creating feature (either an `import` or a `new_body`
    /// maker) and returns the body names registered for it.
    pub(crate) fn step_maker(
        &mut self,
        suppressed: bool,
        id: Option<Id>,
        explicit_names: impl IntoIterator<Item = String>,
        is_import: bool,
    ) -> Vec<String> {
        if suppressed {
            return Vec::new();
        }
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
            let mut allocated = Vec::new();
            for name in names {
                if self.register(name.clone(), id.clone()) {
                    allocated.push(name);
                }
            }
            return allocated;
        }
        let named = explicit_names.into_iter().next();
        if let Some(name) = named {
            if self.register(name.clone(), id.clone()) {
                return vec![name];
            }
        }
        if let Some(name) = self.next_implicit() {
            self.makers.insert(name.clone(), id);
            return vec![name];
        }
        Vec::new()
    }
}

/// Parses `N` from an explicit `BodyN` name.
#[must_use]
pub(crate) fn counted_body_number(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("Body")?;
    if !is_decimal_digits(rest) {
        return None;
    }
    rest.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_handles_suppression_explicit_names_and_invalidation() {
        let mut counter = BodyCounter::<u64>::default();
        assert!(counter
            .step_maker(true, Some(1), ["Body1".to_owned()], true)
            .is_empty());
        assert_eq!(counter.last(), 0);
        assert!(!counter.is_uncounted());

        assert_eq!(
            counter.step_maker(false, Some(2), ["Plate".to_owned()], false),
            ["Plate"]
        );
        assert_eq!(counter.last(), 0);
        assert_eq!(
            counter.step_maker(false, Some(3), std::iter::empty(), false),
            ["Body1"]
        );
        assert_eq!(
            counter.step_maker(false, Some(4), ["Body5".to_owned()], false),
            ["Body5"]
        );
        assert_eq!(
            counter.preview_implicit(2),
            Some(vec!["Body6".into(), "Body7".into()])
        );
        assert_eq!(counter.last(), 5);

        counter.step_move(true, true);
        assert!(!counter.is_uncounted());
        counter.step_move(false, false);
        assert!(!counter.is_uncounted());
        counter.step_move(false, true);
        assert!(counter.is_uncounted());
        assert_eq!(counter.next_implicit(), None);
        assert_eq!(counter.preview_implicit(1), None);
    }

    #[test]
    fn pattern_invalidates_only_for_unsuppressed_body_or_maker_seeds() {
        let mut counter = BodyCounter::<u64>::default();
        counter.step_maker(false, Some(1), std::iter::empty(), false);
        assert!(!counter.step_pattern(true, true, &[1]));
        assert!(!counter.step_pattern(false, false, &[99]));
        assert!(!counter.is_uncounted());
        assert!(counter.step_pattern(false, false, &[1]));
        assert!(counter.is_uncounted());
    }
}
