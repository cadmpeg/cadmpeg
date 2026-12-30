// SPDX-License-Identifier: Apache-2.0
//! Typed scalar frames with contiguous, derived payload positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::scalar::{ShiftedBinary32, ShiftedBinary64, ShiftedScalar};
use cadmpeg_core::nonempty::NonEmpty;

pub(crate) trait AtomWidth {
    fn width(&self) -> u64;
}

impl AtomWidth for ShiftedScalar {
    fn width(&self) -> u64 {
        cadmpeg_core::decode::u64_from_index(self.raw().len())
    }
}

impl AtomWidth for ShiftedBinary32 {
    fn width(&self) -> u64 {
        4
    }
}

impl AtomWidth for ShiftedBinary64 {
    fn width(&self) -> u64 {
        8
    }
}

pub(crate) trait ScalarFrame: Copy + std::fmt::Debug + Eq {
    type Atom: AtomWidth + Clone + std::fmt::Debug + Eq;
    fn prefix_len(self) -> u64;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FramedScalarRun<F: ScalarFrame, O> {
    form: F,
    offset: u64,
    start: u64,
    end: u64,
    values: NonEmpty<(F::Atom, O)>,
}

impl<F: ScalarFrame, O> FramedScalarRun<F, O> {
    pub(crate) fn new(
        form: F,
        offset: u64,
        values: NonEmpty<(F::Atom, O)>,
    ) -> Result<Self, &'static str> {
        let start = offset
            .checked_add(form.prefix_len())
            .ok_or("value_payload_offsets overflow the discriminator")?;
        let end = values
            .iter()
            .try_fold(start, |at, (atom, _)| at.checked_add(atom.width()))
            .ok_or("value_payload_offsets overflow the scalar run")?;
        Ok(Self {
            form,
            offset,
            start,
            end,
            values,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    pub(crate) fn form(&self) -> F {
        self.form
    }

    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, &F::Atom, &O)> + Clone {
        self.values.iter().scan(self.start, |at, (atom, location)| {
            let offset = *at;
            *at = at.checked_add(atom.width())?;
            Some((offset, atom, location))
        })
    }

    pub(crate) fn map_locations<P>(
        self,
        mut map: impl FnMut(u64, O) -> Option<P>,
    ) -> Option<FramedScalarRun<F, P>> {
        let mut at = self.start;
        let values = self.values.try_map(|(atom, location)| {
            let offset = at;
            at = at.checked_add(atom.width())?;
            Some((atom, map(offset, location)?))
        })?;
        Some(FramedScalarRun {
            form: self.form,
            offset: self.offset,
            start: self.start,
            end: self.end,
            values,
        })
    }
}
