// SPDX-License-Identifier: Apache-2.0
//! Typed scalar frames with contiguous, derived payload positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{checked_frame_end, positioned_compact_stream};
use super::scalar::{ShiftedBinary32, ShiftedBinary64, ShiftedScalar};
use cadmpeg_core::nonempty::NonEmpty;

pub(crate) trait AtomWidth {
    fn width(&self) -> usize;
}

impl AtomWidth for ShiftedScalar {
    fn width(&self) -> usize {
        self.raw().len()
    }
}

impl AtomWidth for ShiftedBinary32 {
    fn width(&self) -> usize {
        4
    }
}

impl AtomWidth for ShiftedBinary64 {
    fn width(&self) -> usize {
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

impl<F: ScalarFrame> FramedScalarRun<F, u64> {
    /// The run that the parallel columns of a stored lane state.
    pub(crate) fn from_columns<V, R>(
        form: F,
        offset: u64,
        (values, raw_values): (Vec<V>, Vec<R>),
        value_payload_offsets: Vec<u64>,
        value_source_offsets: Vec<u64>,
        atom: impl Fn(V, R) -> Result<F::Atom, &'static str>,
        (atom_name, length_error): (&str, &str),
    ) -> Result<Self, String> {
        let count = values.len();
        if raw_values.len() != count
            || value_payload_offsets.len() != count
            || value_source_offsets.len() != count
        {
            return Err(length_error.into());
        }
        let values = values
            .into_iter()
            .zip(raw_values)
            .zip(value_source_offsets)
            .map(|((value, raw), source)| Ok((atom(value, raw)?, source)))
            .collect::<Result<Vec<_>, String>>()?;
        let values = NonEmpty::from_admitted_vec(values)
            .ok_or_else(|| format!("values must contain a {atom_name} atom"))?;
        let run = Self::new(form, offset, values)?;
        if !run
            .iter()
            .map(|(offset, _, _)| offset)
            .eq(value_payload_offsets)
        {
            return Err(format!(
                "value_payload_offsets must follow the contiguous {atom_name} atoms"
            ));
        }
        Ok(run)
    }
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
        let end = checked_frame_end(start, 0, values.iter().map(|(atom, _)| atom.width()))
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
        positioned_compact_stream(
            self.values.iter(),
            self.start,
            |(atom, _)| atom.width(),
            |(atom, location), offset| (offset, atom, location),
        )
    }

    pub(crate) fn map_locations<P>(
        self,
        mut map: impl FnMut(u64, O) -> Option<P>,
    ) -> Option<FramedScalarRun<F, P>> {
        let mut at = self.start;
        let values = self.values.try_map(|(atom, location)| {
            let offset = at;
            at = super::checked_relocate(at, atom.width())?;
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
