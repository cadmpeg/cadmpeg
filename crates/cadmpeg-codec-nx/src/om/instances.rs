// SPDX-License-Identifier: Apache-2.0
//! Complete multi-instance selector groups and their trailing references.

use super::compact::LocatedCompactIndex;
use super::reference_index::FeatureReferenceToken;
use super::PayloadObjectReference;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MultiInstanceOutputs<O> {
    selectors: Vec<LocatedCompactIndex<O>>,
    references: Vec<PayloadObjectReference<FeatureReferenceToken, O>>,
}

impl<O> MultiInstanceOutputs<O> {
    pub(crate) fn new(
        rows: Vec<(LocatedCompactIndex<O>, u8)>,
        references: Vec<PayloadObjectReference<FeatureReferenceToken, O>>,
    ) -> Result<Self, &'static str> {
        Self::validate(&rows, &references)?;
        Ok(Self {
            selectors: rows.into_iter().map(|(selector, _)| selector).collect(),
            references,
        })
    }

    fn validate(
        rows: &[(LocatedCompactIndex<O>, u8)],
        references: &[PayloadObjectReference<FeatureReferenceToken, O>],
    ) -> Result<(), &'static str> {
        if !(1..=254).contains(&rows.len()) {
            return Err("selectors: must contain 1 through 254 rows");
        }
        if !(1..=254).contains(&references.len()) {
            return Err("trailing_object_indices: must contain 1 through 254 references");
        }
        for (position, (selector, ordinal)) in rows.iter().enumerate() {
            let preceding = rows[..position]
                .iter()
                .filter(|(prior, _)| prior.atom.value() == selector.atom.value())
                .count();
            if usize::from(*ordinal) != preceding + 2 {
                return Err("ordinals: each selector must enumerate instances from two");
            }
        }
        if rows.iter().any(|(selector, _)| {
            rows.iter()
                .filter(|(other, _)| other.atom.value() == selector.atom.value())
                .count()
                != references.len()
        }) {
            return Err("trailing_object_indices: each selector must cover every instance");
        }
        Ok(())
    }

    pub(crate) fn selectors(&self) -> &[LocatedCompactIndex<O>] {
        &self.selectors
    }

    pub(crate) fn references(&self) -> &[PayloadObjectReference<FeatureReferenceToken, O>] {
        &self.references
    }

    #[cfg(test)]
    pub(crate) fn ordinals(&self) -> impl ExactSizeIterator<Item = u8> + '_ {
        self.selectors
            .iter()
            .enumerate()
            .map(move |(position, selector)| {
                let preceding = self.selectors[..position]
                    .iter()
                    .filter(|prior| prior.atom.value() == selector.atom.value())
                    .count();
                u8::try_from(preceding + 2).expect("validated selector count fits u8")
            })
    }

    pub(crate) fn map_offsets<P>(self, mut map: impl FnMut(O) -> P) -> MultiInstanceOutputs<P> {
        let mut selectors = Vec::new();
        for selector in self.selectors {
            selectors.push(LocatedCompactIndex {
                atom: selector.atom,
                offset: map(selector.offset),
            });
        }
        let mut references = Vec::new();
        for reference in self.references {
            references.push(PayloadObjectReference {
                token: reference.token,
                offset: map(reference.offset),
            });
        }
        MultiInstanceOutputs {
            selectors,
            references,
        }
    }
}
