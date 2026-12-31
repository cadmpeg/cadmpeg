// SPDX-License-Identifier: Apache-2.0
//! Nonempty counted attribute values with finite floating-point lanes.

use crate::pointer;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Deserializer, Serialize};

/// A scalar shape that admits one counted value lane.
pub trait CountedValue: Sized {
    /// Checked storage form of one value.
    type Checked: Serialize;
    /// Source width of one value in bytes.
    const WIDTH: usize;
    /// Read one value from its exact-width source bytes.
    fn read(bytes: &[u8]) -> Option<Self>;
    /// Apply the scalar invariant to this value.
    fn admit(self) -> Option<Self::Checked>;
    /// Recover the source value from the checked form.
    #[cfg(test)]
    fn raw(value: &Self::Checked) -> Self;
}

impl CountedValue for u32 {
    type Checked = u32;
    const WIDTH: usize = 4;

    fn read(bytes: &[u8]) -> Option<Self> {
        View::u32_be_at(bytes, 0)
    }
    fn admit(self) -> Option<Self::Checked> {
        Some(self)
    }
    #[cfg(test)]
    fn raw(value: &Self::Checked) -> Self {
        *value
    }
}

impl CountedValue for f64 {
    type Checked = cadmpeg_ir::scalar::FiniteReal;
    const WIDTH: usize = 8;

    fn read(bytes: &[u8]) -> Option<Self> {
        View::f64_be_at(bytes, 0)
    }

    fn admit(self) -> Option<Self::Checked> {
        Self::Checked::new(self)
    }
    #[cfg(test)]
    fn raw(value: &Self::Checked) -> Self {
        value.get()
    }
}

impl CountedValue for [f64; 3] {
    type Checked = cadmpeg_ir::scalar::FiniteVector<3>;
    const WIDTH: usize = 24;

    fn read(bytes: &[u8]) -> Option<Self> {
        crate::xt::vec3_at::vec3_be_at(bytes, 0)
    }

    fn admit(self) -> Option<Self::Checked> {
        Self::Checked::new(self)
    }
    #[cfg(test)]
    fn raw(value: &Self::Checked) -> Self {
        value.get()
    }
}

impl CountedValue for [[f64; 3]; 2] {
    type Checked = [cadmpeg_ir::scalar::FiniteVector<3>; 2];
    const WIDTH: usize = 48;

    fn read(bytes: &[u8]) -> Option<Self> {
        Some([
            <[f64; 3]>::read(bytes)?,
            <[f64; 3]>::read(bytes.get(24..)?)?,
        ])
    }

    fn admit(self) -> Option<Self::Checked> {
        let [first, second] = self;
        Some([
            cadmpeg_ir::scalar::FiniteVector::new(first)?,
            cadmpeg_ir::scalar::FiniteVector::new(second)?,
        ])
    }
    #[cfg(test)]
    fn raw(value: &Self::Checked) -> Self {
        value.map(cadmpeg_ir::scalar::FiniteVector::get)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
/// A nonempty numeric lane of admitted values.
pub struct CountedValues<T: CountedValue>(Vec<T::Checked>);

impl<T: CountedValue> CountedValues<T> {
    /// Admit a nonempty value list whose values pass the scalar invariant.
    pub fn new(values: Vec<T>) -> Result<Self, &'static str> {
        if values.is_empty() {
            return Err("values must be nonempty and finite");
        }
        let values = values
            .into_iter()
            .map(T::admit)
            .collect::<Option<Vec<_>>>()
            .ok_or("values must be nonempty and finite")?;
        Ok(Self(values))
    }

    /// Borrow the admitted values.
    pub fn as_slice(&self) -> &[T::Checked] {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn raw_values(&self) -> Vec<T> {
        self.0.iter().map(T::raw).collect()
    }
}

pub(super) struct BorrowedValues<'a, T: CountedValue> {
    bytes: &'a [u8],
    marker: std::marker::PhantomData<T>,
}
impl<'a, T: CountedValue> BorrowedValues<'a, T> {
    pub(super) fn new(bytes: &'a [u8]) -> Option<Self> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(T::WIDTH) {
            return None;
        }
        if bytes
            .chunks_exact(T::WIDTH)
            .any(|bytes| T::read(bytes).and_then(T::admit).is_none())
        {
            return None;
        }
        Some(Self {
            bytes,
            marker: std::marker::PhantomData,
        })
    }
    pub(super) fn materialize(self) -> Result<CountedValues<T>, CodecError> {
        let mut values = Vec::new();
        for bytes in self.bytes.chunks_exact(T::WIDTH) {
            let value = T::read(bytes)
                .and_then(T::admit)
                .ok_or_else(|| CodecError::malformed("invalid admitted numeric lane"))?;
            values.push(value);
        }
        Ok(CountedValues(values))
    }
}

/// The end of the `count` non-zero encoded references at `at`.
pub(super) fn nonzero_references_end(bytes: &[u8], at: usize, count: usize) -> Option<usize> {
    let shortest = at.checked_add(count.checked_mul(2)?)?;
    bytes.get(at..shortest)?;
    let mut end = at;
    for _ in 0..count {
        (pointer::read_at(bytes, &mut end)? != 0).then_some(())?;
    }
    Some(end)
}

/// A nonempty lane of whole encoded references.
pub(super) struct ReferenceLane<'a>(View<'a>);

impl<'a> ReferenceLane<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Option<Self> {
        (!bytes.is_empty()).then_some(())?;
        let lane = View::over_retained(bytes);
        let mut view = lane;
        while view.remaining() > 0 {
            pointer::read(&mut view)?;
        }
        Some(Self(lane))
    }

    /// The encoded index of each reference; the null index is `1`. A wire zero
    /// is the null reference of base 11000.
    pub(super) fn materialize(self) -> Result<CountedValues<u32>, CodecError> {
        let mut view = self.0;
        let mut values = Vec::new();
        while view.remaining() > 0 {
            let value = pointer::read(&mut view)
                .ok_or_else(|| CodecError::malformed("invalid admitted reference lane"))?;
            values.push(value.max(1));
        }
        Ok(CountedValues(values))
    }
}

impl<'de, T: CountedValue + Deserialize<'de>> Deserialize<'de> for CountedValues<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated::<_, Vec<T>, _>(
            deserializer,
            |values| Self::new(values).ok(),
            "values must be nonempty and finite",
        )
    }
}
