// SPDX-License-Identifier: Apache-2.0
//! Counts and coverage borrowed from the sequential Deltas owner.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::records::deltas::{DeltasRecords, EventContent};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub struct Census<'r, 's> {
    records: &'r DeltasRecords<'s>,
}

impl<'r, 's> Census<'r, 's> {
    pub(crate) fn new(records: &'r DeltasRecords<'s>) -> Self {
        Self { records }
    }

    pub fn bytes_decoded(self) -> usize {
        self.records.suffix().start
    }

    pub fn instance_count(self) -> usize {
        self.records
            .events()
            .iter()
            .filter(|event| matches!(event.content(), EventContent::Instance(_)))
            .count()
    }

    pub fn schema_count(self) -> usize {
        self.records.definitions().len()
    }

    pub fn full_counts(self) -> BTreeMap<&'static str, usize> {
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for event in self.records.events() {
            let EventContent::Instance(instance) = event.content() else {
                continue;
            };
            let family = crate::records::node_type::name(instance.definition().plan().kind)
                .unwrap_or("CUSTOM");
            let count = counts.entry(family).or_insert(0_usize);
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        }
        counts
    }
}
