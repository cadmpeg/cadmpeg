// SPDX-License-Identifier: Apache-2.0
//! What the writer leaves out of records, told once for each reason.

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;

use super::Builder;
use crate::loss::StepLossCode;

/// A kind of record whose omissions are told by reason.
pub(super) trait Charged {
    const NOUN: &'static str;
    const OMITTED: StepLossCode;
    const REDUCED: StepLossCode;
    const ASSUMED: StepLossCode;

    fn id(&self) -> &str;
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Omitted,
    Reduced,
    Assumed,
}

pub(super) struct Charges<'a, T> {
    ids: BTreeMap<(Kind, &'static str), BTreeSet<&'a str>>,
    record: PhantomData<&'a T>,
}

impl<T> Default for Charges<'_, T> {
    fn default() -> Self {
        Self {
            ids: BTreeMap::new(),
            record: PhantomData,
        }
    }
}

impl<'a, T: Charged> Charges<'a, T> {
    pub(super) fn not_written(&mut self, record: &'a T, why: &'static str) {
        self.add(Kind::Omitted, record, why);
    }

    pub(super) fn reduced(&mut self, record: &'a T, what: &'static str) {
        self.add(Kind::Reduced, record, what);
    }

    pub(super) fn assumed(&mut self, record: &'a T, what: &'static str) {
        self.add(Kind::Assumed, record, what);
    }

    fn add(&mut self, kind: Kind, record: &'a T, what: &'static str) {
        self.ids
            .entry((kind, what))
            .or_default()
            .insert(record.id());
    }
}

impl Builder<'_> {
    pub(super) fn charge<T: Charged>(&mut self, charges: &Charges<'_, T>) {
        for ((kind, what), ids) in &charges.ids {
            let (code, verb) = match kind {
                Kind::Omitted => (T::OMITTED, "were not written to STEP;"),
                Kind::Reduced => (T::REDUCED, "were written to STEP without"),
                Kind::Assumed => (T::ASSUMED, "were written to STEP with an assumed"),
            };
            self.charge_ids(code, T::NOUN, &format!("{verb} {what}"), ids);
        }
    }

    pub(super) fn charge_ids(
        &mut self,
        code: StepLossCode,
        noun: &str,
        what: &str,
        ids: &BTreeSet<&str>,
    ) {
        let message = format!(
            "{} {noun} {what}: {}",
            ids.len(),
            listed(ids.iter().copied())
        );
        self.loss(code, message);
    }
}

pub(super) fn listed<'i>(ids: impl IntoIterator<Item = &'i str>) -> String {
    ids.into_iter().collect::<Vec<_>>().join(", ")
}
