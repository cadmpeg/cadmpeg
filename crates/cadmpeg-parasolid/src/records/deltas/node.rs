// SPDX-License-Identifier: Apache-2.0
//! By-name field access to the node instances of a Deltas stream.

use super::{Event, EventContent, Instance};
use crate::records::instance::FieldValue;
use crate::records::{DataType, SchemaPlan};
use cadmpeg_core::decode::View;
use std::ops::Range;

/// One Deltas node instance with field access by schema name. A pointer field
/// element is a target node index and a status byte.
#[derive(Debug, Clone)]
pub struct DeltasNode<'r> {
    source: &'r [u8],
    range: Range<usize>,
    instance: &'r Instance,
}

impl<'r> DeltasNode<'r> {
    #[cfg(test)]
    /// Every element of the named field, decoded by its schema type.
    #[must_use]
    pub(crate) fn values(&self, name: &str) -> Option<Vec<FieldValue>> {
        self.values_at(self.position(name)?)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// The target of every transmitted pointer element, in field order; the
    /// null index is `1`.
    #[must_use]
    pub(crate) fn pointer_targets(&self) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        for (index, field) in self.instance.definition().plan().fields.iter().enumerate() {
            if field.data_type != DataType::Pointer {
                continue;
            }
            for value in self.values_at(index)? {
                let FieldValue::Pointer { target, .. } = value else {
                    return None;
                };
                out.push(target.get());
            }
        }
        Some(out)
    }

    #[cfg(test)]
    /// The points of a variable Hvec field: the first three reals of each
    /// row.
    #[must_use]
    pub(crate) fn hvec_points(&self, name: &str) -> Option<Vec<[f64; 3]>> {
        self.variable(name, DataType::Hvec)?;
        self.values(name)?
            .into_iter()
            .map(|value| match value {
                FieldValue::HvecBits(row) => {
                    Some([row[0], row[1], row[2]].map(|bits| f64::from_bits(bits.to_bits())))
                }
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    /// A view over the named field when it is a variable field of `data_type`.
    fn variable(&self, name: &str, data_type: DataType) -> Option<View<'r>> {
        let index = self.position(name)?;
        let field = self.instance.definition().plan().fields.get(index)?;
        (field.data_type == data_type && field.n_elements == 1).then_some(())?;
        let range = self.instance.fields().get(index)?.clone();
        Some(View::over_retained(self.source.get(range)?))
    }

    #[cfg(test)]
    /// The target and status byte of a scalar pointer field.
    #[must_use]
    pub(crate) fn pointer_status(&self, name: &str) -> Option<(u32, bool)> {
        match self.scalar(name, DataType::Pointer)? {
            FieldValue::Pointer { target, status } => Some((target.get(), status)),
            _ => None,
        }
    }

    #[cfg(test)]
    /// The target of a scalar pointer field.
    #[must_use]
    pub(crate) fn pointer(&self, name: &str) -> Option<u32> {
        self.pointer_status(name).map(|(target, _)| target)
    }

    #[cfg(test)]
    /// The value of a scalar byte field.
    #[must_use]
    pub(crate) fn byte(&self, name: &str) -> Option<u8> {
        match self.scalar(name, DataType::Byte)? {
            FieldValue::Byte(value) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    /// The value of a scalar vector field.
    #[must_use]
    pub(crate) fn vector(&self, name: &str) -> Option<[f64; 3]> {
        let mut view = self.scalar_view(name, DataType::Vector)?;
        let mut out = [0.0; 3];
        for value in &mut out {
            *value = f64::from_bits(view.u64_be()?);
        }
        Some(out)
    }

    #[cfg(test)]
    fn position(&self, name: &str) -> Option<usize> {
        self.instance
            .definition()
            .plan()
            .fields
            .iter()
            .position(|field| field.name.as_str() == name)
    }

    #[cfg(test)]
    /// The single element of a scalar field of `data_type`.
    fn scalar(&self, name: &str, data_type: DataType) -> Option<FieldValue> {
        let mut view = self.scalar_view(name, data_type)?;
        let value = FieldValue::read(data_type, &mut view)?;
        (view.remaining() == 0).then_some(value)
    }

    #[cfg(test)]
    fn scalar_view(&self, name: &str, data_type: DataType) -> Option<View<'r>> {
        let index = self.position(name)?;
        let field = self.instance.definition().plan().fields.get(index)?;
        (field.data_type == data_type && field.n_elements == 0 && field.transmit).then_some(())?;
        let range = self.instance.fields().get(index)?.clone();
        Some(View::over_retained(self.source.get(range)?))
    }

    /// The node instance of `event` over the stream `source`, when the event
    /// holds one.
    #[must_use]
    pub fn of_event(source: &'r [u8], event: &'r Event) -> Option<Self> {
        match event.content() {
            EventContent::Instance(instance) => Some(Self {
                source,
                range: event.range(),
                instance,
            }),
            _ => None,
        }
    }

    /// The node's effective field list.
    pub(crate) fn plan(&self) -> &'r SchemaPlan {
        self.instance.definition().plan()
    }

    /// The declaration of the node's type, after its type tag, from the
    /// type's first use in the stream.
    pub(crate) fn declaration(&self) -> Option<&'r [u8]> {
        let range = self.instance.definition().declaration();
        self.source.get(range.start.checked_add(2)?..range.end)
    }

    /// The node as a partition encodes it: its variable count, identity, and
    /// fields, with no status byte after a pointer element and the
    /// `(x, y, z)` row of each Hvec value.
    pub(crate) fn primary_encoding(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        if let Some(count) = self.instance.variable_length() {
            out.extend(count.to_be_bytes());
        }
        let fields = self.instance.fields();
        let identity_end = fields.first().map_or(self.range.end, |field| field.start);
        out.extend_from_slice(self.source.get(self.instance.identity_at()..identity_end)?);
        for (index, (field, range)) in self.plan().fields.iter().zip(fields).enumerate() {
            if !matches!(field.data_type, DataType::Pointer | DataType::Hvec) {
                out.extend_from_slice(self.source.get(range.clone())?);
                continue;
            }
            for value in self.values_at(index)? {
                match value {
                    FieldValue::Pointer { target, .. } => {
                        crate::pointer::write(&mut out, target.get())?;
                    }
                    FieldValue::HvecBits(row) => {
                        for real in &row[..3] {
                            out.extend(real.to_bits().to_be_bytes());
                        }
                    }
                    _ => return None,
                }
            }
        }
        Some(out)
    }

    /// Every element of the field at `index` in the effective field list.
    #[must_use]
    pub fn values_at(&self, index: usize) -> Option<Vec<FieldValue>> {
        let data_type = self
            .instance
            .definition()
            .plan()
            .fields
            .get(index)?
            .data_type;
        let range = self.instance.fields().get(index)?.clone();
        let mut view = View::over_retained(self.source.get(range)?);
        let mut out = Vec::new();
        while view.remaining() > 0 {
            out.push(FieldValue::read(data_type, &mut view)?);
        }
        Some(out)
    }

    /// Node type.
    #[must_use]
    pub(crate) fn kind(&self) -> u16 {
        self.instance.definition().plan().kind
    }

    /// Encoded node index.
    #[must_use]
    pub fn index(&self) -> u32 {
        u32::from(self.instance.xmt())
    }

    /// Byte range of the instance, from its type tag.
    #[must_use]
    pub(crate) fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

#[cfg(test)]
mod tests;
