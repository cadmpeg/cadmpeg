// SPDX-License-Identifier: Apache-2.0
//! Field access by schema name over one framed node.

use super::{has_base_layout, has_mesh_body_layout, PrimaryEnd, PrimaryRecord, PrimaryRecords};
use crate::records::{BaseVersion, DataType, SchemaPlan};
use cadmpeg_core::decode::View;
use std::ops::Range;

use crate::records::fields::NULL_REAL;

/// One framed node of a node sequence, with its fields addressed by name.
#[derive(Debug, Clone, Copy)]
pub struct Node<'r> {
    source: &'r [u8],
    record: &'r PrimaryRecord,
    version: BaseVersion,
}

impl<'a> PrimaryRecords<'a> {
    /// Rebase previously checked fields in a replay. Read declarations afresh
    /// and check the plan before using any saved widths of that kind. Repeated
    /// markers and nonstandard headers use the ordinary reader.
    pub(crate) fn replay(
        stream: &'a [u8],
        expected: &[crate::deltas::replay::WrittenNode],
        plans: &std::collections::BTreeMap<u16, SchemaPlan>,
    ) -> Option<Self> {
        use super::{HeaderRead, Sequence, Step};
        use crate::deltas::replay::FieldLayout;
        let HeaderRead::Framed(header, start) = super::header(stream, Sequence::Transmit) else {
            return None;
        };
        if header.version == BaseVersion::V11000 {
            return None;
        }
        let mut view = View::over_retained(stream);
        view.seek(start)?;
        let mut schemas = std::collections::BTreeMap::new();
        let slot_count = usize::from(header.maximum).checked_add(1)?;
        let mut schema_slots: Vec<Option<std::rc::Rc<SchemaPlan>>> = Vec::new();
        schema_slots.try_reserve_exact(slot_count).ok()?;
        schema_slots.resize_with(slot_count, || None);
        let mut records = Vec::with_capacity(expected.len());
        for image in expected {
            let start = view.position();
            let slot = usize::from(image.kind);
            if let (Some(Some(definition)), Some(fields)) =
                (schema_slots.get(slot), image.layout.get())
            {
                let payload = start.checked_add(std::mem::size_of::<u16>())?;
                let identity_at =
                    payload.checked_add(fields.count.map_or(0, |_| std::mem::size_of::<u32>()))?;
                let mut at = identity_at.checked_add(fields.identity_width)?;
                let mut ranges = Vec::with_capacity(fields.widths.len());
                for width in &fields.widths {
                    let end = at.checked_add(*width)?;
                    ranges.push(at..end);
                    at = end;
                }
                if at != image.end {
                    return None;
                }
                view.seek(at)?;
                records.push(PrimaryRecord {
                    definition: std::rc::Rc::clone(definition),
                    xmt: crate::xmt::NonNullXmt::try_from(image.xmt).ok()?,
                    range: start..at,
                    identity_at,
                    variable_length: fields.count,
                    fields: ranges,
                });
            } else {
                let first = schema_slots.get(slot).and_then(Option::as_ref).is_none();
                let Step::Record(record) = super::step(&mut view, header, &mut schemas).ok()?
                else {
                    return None;
                };
                if record.range.end != image.end
                    || record.definition.kind != image.kind
                    || u32::from(record.xmt) != image.xmt
                    || (first && record.definition.as_ref() != plans.get(&image.kind)?)
                {
                    return None;
                }
                if first && slot < schema_slots.len() {
                    schema_slots[slot] = Some(std::rc::Rc::clone(&record.definition));
                }
                if image.layout.get().is_none() {
                    let layout = FieldLayout {
                        count: record.variable_length,
                        identity_width: record
                            .fields
                            .first()
                            .map_or(record.range.end, |field| field.start)
                            - record.identity_at,
                        widths: record.fields.iter().map(ExactSizeIterator::len).collect(),
                    };
                    drop(image.layout.set(layout));
                }
                records.push(record);
            }
        }
        let start = view.position();
        if !matches!(
            super::step(&mut view, header, &mut schemas).ok()?,
            Step::Terminator
        ) {
            return None;
        }
        Some(Self {
            source: stream,
            version: header.version,
            header,
            schemas,
            records,
            end: PrimaryEnd::Terminated {
                terminator: start..view.position(),
                suffix: view.position()..stream.len(),
            },
            terminator_required: true,
            assumed: header.assumed,
        })
    }

    /// Keep every descriptor, array and wrapper used by the NURBS joins.
    /// A duplicate or an absent field must still reach the lane reader.
    pub(crate) fn nurbs_records(&self) -> Self {
        use crate::records::node_type::{
            BSPLINE_VERTICES, B_CURVE, B_SURFACE, KNOT_MULT, KNOT_SET, NURBS_CURVE, NURBS_SURF,
        };
        let records = self
            .records
            .iter()
            .filter(|record| {
                matches!(
                    record.definition.kind,
                    B_SURFACE
                        | B_CURVE
                        | NURBS_SURF
                        | NURBS_CURVE
                        | KNOT_MULT
                        | KNOT_SET
                        | BSPLINE_VERTICES
                )
            })
            .cloned()
            .collect();
        Self {
            source: self.source,
            version: self.version,
            header: self.header,
            schemas: self.schemas.clone(),
            records,
            end: self.end.clone(),
            terminator_required: self.terminator_required,
            assumed: self.assumed,
        }
    }

    /// Framed nodes in stream order.
    pub fn nodes(&self) -> impl Iterator<Item = Node<'_>> {
        self.records.iter().map(|record| Node {
            source: self.source,
            record,
            version: self.version,
        })
    }

    /// `record`, read by [`PrimaryRecords::read_at`], as a node of this
    /// sequence.
    #[must_use]
    pub(crate) fn node<'r>(&'r self, record: &'r PrimaryRecord) -> Node<'r> {
        Node {
            source: self.source,
            record,
            version: self.version,
        }
    }

    /// The stream the node sequence frames.
    #[must_use]
    pub const fn source(&self) -> &'a [u8] {
        self.source
    }

    /// Whether the node sequence ends at its terminator.
    #[must_use]
    pub const fn is_terminated(&self) -> bool {
        matches!(self.end, PrimaryEnd::Terminated { .. })
    }

    /// The bytes before the first node and the bytes from the terminator to
    /// the end of the stream, when the node sequence reaches its terminator.
    pub(crate) fn frame(&self) -> Option<(&'a [u8], &'a [u8])> {
        let PrimaryEnd::Terminated { terminator, .. } = &self.end else {
            return None;
        };
        let start = self
            .records
            .first()
            .map_or(terminator.start, |record| record.range.start);
        Some((
            self.source.get(..start)?,
            self.source.get(terminator.start..)?,
        ))
    }
}

impl<'r> Node<'r> {
    /// The encoded index of every transmitted pointer element, in field
    /// order; the null index is `1`.
    #[must_use]
    pub(crate) fn pointer_targets(&self) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        for (field, range) in self
            .record
            .definition
            .fields
            .iter()
            .zip(&self.record.fields)
        {
            if field.data_type != DataType::Pointer {
                continue;
            }
            let mut view = View::over_retained(self.source.get(range.clone())?);
            while view.remaining() > 0 {
                out.push(crate::pointer::read(&mut view).filter(|value| *value != 0)?);
            }
        }
        Some(out)
    }

    /// The node type.
    #[must_use]
    pub fn kind(&self) -> u16 {
        self.record.definition.kind
    }

    /// The node's encoded index, which pointer fields of other nodes name.
    #[must_use]
    pub fn index(&self) -> u32 {
        u32::from(self.record.xmt)
    }

    /// The node's byte range in the stream, from its type to its last field.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.record.range.clone()
    }

    /// The framed field layout of this node, for fast replay without re-framing.
    pub(crate) fn field_layout(&self) -> crate::deltas::replay::FieldLayout {
        crate::deltas::replay::FieldLayout {
            count: self.record.variable_length,
            identity_width: self
                .record
                .fields
                .first()
                .map_or(self.record.range.end, |field| field.start)
                - self.record.identity_at,
            widths: self
                .record
                .fields
                .iter()
                .map(ExactSizeIterator::len)
                .collect(),
        }
    }

    /// The node's effective field list.
    pub(crate) fn plan(&self) -> &'r SchemaPlan {
        &self.record.definition
    }

    /// The bytes between the node's type and its variable count or identity:
    /// its type's declaration when the node is the first of its type in the
    /// stream, else empty.
    pub(crate) fn declaration(&self) -> Option<&'r [u8]> {
        self.source
            .get(self.record.range.start.checked_add(2)?..self.encoding_start()?)
    }

    /// The node's variable count, identity, and fields.
    pub(crate) fn encoding(&self) -> Option<&'r [u8]> {
        self.source
            .get(self.encoding_start()?..self.record.range.end)
    }

    fn encoding_start(&self) -> Option<usize> {
        let count = if self.record.variable_length.is_some() {
            4
        } else {
            0
        };
        self.record.identity_at.checked_sub(count)
    }

    /// Whether each base field of the node's type has its base name,
    /// encoding, and position at the start of the node's fields.
    #[must_use]
    pub(crate) fn has_base_layout(&self) -> bool {
        has_base_layout(self.version, self.record)
    }

    /// Whether the node is a BODY whose effective field list is the 33-, 34-,
    /// 35-, or 36-field list, each base field in its base encoding and role.
    #[must_use]
    pub fn has_mesh_body_layout(&self) -> bool {
        has_mesh_body_layout(self.version, self.record)
    }

    /// Where the node's first field starts, after its header.
    #[must_use]
    pub(crate) fn fields_start(&self) -> Option<usize> {
        self.record.fields.first().map(|field| field.start)
    }

    /// The byte range of the named field in the stream.
    #[must_use]
    pub fn field_range(&self, name: &str) -> Option<Range<usize>> {
        let index = self
            .record
            .definition
            .fields
            .iter()
            .position(|field| field.name.as_str() == name)?;
        self.record.fields.get(index).cloned()
    }

    /// A view over the named field when it is a transmitted scalar of
    /// `data_type`; an array, a variable field, or another type gives `None`.
    fn scalar(&self, name: &str, data_type: DataType) -> Option<View<'r>> {
        let fields = &self.record.definition.fields;
        let index = fields
            .iter()
            .position(|field| field.name.as_str() == name)?;
        let field = fields.get(index)?;
        (field.data_type == data_type && field.n_elements == 0).then_some(())?;
        let range = self.record.fields.get(index)?.clone();
        Some(View::over_retained(self.source.get(range)?))
    }

    /// One encoded pointer value from `view`.
    ///
    /// Base 11000 reads a wire-zero cell as the null index `1`; the older bases
    /// do not frame a zero cell at all.
    fn encoded_pointer(&self, view: &mut View<'_>) -> Option<u32> {
        match (crate::pointer::read(view)?, self.version) {
            (0, BaseVersion::V11000) => Some(1),
            (0, _) => None,
            (value, _) => Some(value),
        }
    }

    /// The encoded index a scalar pointer field names; the null index is `1`.
    #[must_use]
    pub fn pointer(&self, name: &str) -> Option<u32> {
        self.encoded_pointer(&mut self.scalar(name, DataType::Pointer)?)
    }

    /// The encoded indices of the named scalar pointer fields, in order.
    #[must_use]
    pub(crate) fn pointers<const N: usize>(&self, names: [&str; N]) -> Option<[u32; N]> {
        let mut out = [0; N];
        for (value, name) in out.iter_mut().zip(names) {
            *value = self.pointer(name)?;
        }
        Some(out)
    }

    /// The value of a scalar short field.
    #[must_use]
    pub fn short(&self, name: &str) -> Option<u16> {
        self.scalar(name, DataType::Short)?.u16_be()
    }

    /// The value of a scalar logical field.
    #[must_use]
    pub fn logical(&self, name: &str) -> Option<bool> {
        match self.scalar(name, DataType::Logical)?.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// A schema-checked numeric lane with the declared byte length.
    pub(crate) fn numeric_lane_range(
        &self,
        name: &str,
        data_type: DataType,
    ) -> Option<Range<usize>> {
        let width = match data_type {
            DataType::Real => 8,
            DataType::Short => 2,
            _ => return None,
        };
        let count = usize::try_from(self.record.variable_length?).ok()?;
        let range = self.variable_range(name, data_type)?;
        (self.source.get(range.clone())?.len() == count.checked_mul(width)?).then_some(range)
    }

    /// A view over a typed variable field and its element count.
    fn variable(&self, name: &str, data_type: DataType) -> Option<(View<'r>, usize)> {
        let count = usize::try_from(self.record.variable_length?).ok()?;
        let range = self.variable_range(name, data_type)?;
        Some((View::over_retained(self.source.get(range)?), count))
    }

    /// The byte range of the named field when it is a transmitted variable
    /// field of `data_type`.
    #[must_use]
    pub(crate) fn variable_range(&self, name: &str, data_type: DataType) -> Option<Range<usize>> {
        let fields = &self.record.definition.fields;
        let index = fields
            .iter()
            .position(|field| field.name.as_str() == name)?;
        let field = fields.get(index)?;
        (field.data_type == data_type && field.n_elements == 1 && field.transmit).then_some(())?;
        self.record.fields.get(index).cloned()
    }

    /// A view over the named field when it is a fixed array of `N` elements
    /// of `data_type`.
    fn fixed<const N: usize>(&self, name: &str, data_type: DataType) -> Option<View<'r>> {
        let fields = &self.record.definition.fields;
        let index = fields
            .iter()
            .position(|field| field.name.as_str() == name)?;
        let field = fields.get(index)?;
        let extent = usize::try_from(field.n_elements).ok()?;
        (field.data_type == data_type && extent == N && N > 1).then_some(())?;
        let range = self.record.fields.get(index)?.clone();
        Some(View::over_retained(self.source.get(range)?))
    }

    /// The nonzero encoded indices of a fixed pointer array of `N` elements.
    #[must_use]
    pub fn pointer_array<const N: usize>(&self, name: &str) -> Option<[u32; N]> {
        let mut view = self.fixed::<N>(name, DataType::Pointer)?;
        let mut out = [0; N];
        for value in &mut out {
            *value = self.encoded_pointer(&mut view)?;
        }
        Some(out)
    }

    /// The values of a fixed byte array of `N` elements.
    #[must_use]
    pub(crate) fn byte_array<const N: usize>(&self, name: &str) -> Option<[u8; N]> {
        let mut view = self.fixed::<N>(name, DataType::Byte)?;
        view.take(N)?.try_into().ok()
    }

    /// The values of a fixed logical array of the extent its schema
    /// declares; `None` when an element is outside `0` and `1`.
    #[must_use]
    pub(crate) fn logicals(&self, name: &str) -> Option<Vec<bool>> {
        let fields = &self.record.definition.fields;
        let index = fields
            .iter()
            .position(|field| field.name.as_str() == name)?;
        let field = fields.get(index)?;
        (field.data_type == DataType::Logical && field.n_elements > 1).then_some(())?;
        let range = self.record.fields.get(index)?.clone();
        self.source
            .get(range)?
            .iter()
            .map(|value| match value {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            })
            .collect()
    }

    /// The values of a fixed real array of `N` elements.
    #[must_use]
    pub fn real_array<const N: usize>(&self, name: &str) -> Option<[f64; N]> {
        let mut view = self.fixed::<N>(name, DataType::Real)?;
        let mut out = [0.0; N];
        for value in &mut out {
            *value = f64::from_bits(view.u64_be()?);
        }
        Some(out)
    }

    /// The values of a variable real field.
    #[must_use]
    pub fn reals(&self, name: &str) -> Option<Vec<f64>> {
        let (mut view, count) = self.variable(name, DataType::Real)?;
        (0..count)
            .map(|_| view.u64_be().map(f64::from_bits))
            .collect()
    }

    /// The rows of a variable Hvec field, each a point of three reals.
    #[must_use]
    pub fn hvec_points(&self, name: &str) -> Option<Vec<[f64; 3]>> {
        let (mut view, count) = self.variable(name, DataType::Hvec)?;
        (0..count)
            .map(|_| {
                let mut point = [0.0; 3];
                for value in &mut point {
                    *value = f64::from_bits(view.u64_be()?);
                }
                Some(point)
            })
            .collect()
    }

    /// The values of a variable vector field, each three reals.
    #[must_use]
    pub(crate) fn vectors(&self, name: &str) -> Option<Vec<[f64; 3]>> {
        let (mut view, count) = self.variable(name, DataType::Vector)?;
        (0..count)
            .map(|_| {
                let mut vector = [0.0; 3];
                for value in &mut vector {
                    *value = f64::from_bits(view.u64_be()?);
                }
                Some(vector)
            })
            .collect()
    }

    /// The values of a variable character field.
    #[must_use]
    pub fn chars(&self, name: &str) -> Option<Vec<u8>> {
        let (mut view, count) = self.variable(name, DataType::Char)?;
        view.take(count).map(<[u8]>::to_vec)
    }

    /// The values of a variable byte field.
    #[must_use]
    pub(crate) fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let (mut view, count) = self.variable(name, DataType::Byte)?;
        view.take(count).map(<[u8]>::to_vec)
    }

    /// The values of a variable integer field.
    #[must_use]
    pub(crate) fn integers(&self, name: &str) -> Option<Vec<u32>> {
        let (mut view, count) = self.variable(name, DataType::Integer)?;
        (0..count).map(|_| view.u32_be()).collect()
    }

    /// The encoded indices of a variable pointer field; the null index is `1`.
    #[must_use]
    pub fn pointer_list(&self, name: &str) -> Option<Vec<u32>> {
        let (mut view, count) = self.variable(name, DataType::Pointer)?;
        (0..count)
            .map(|_| self.encoded_pointer(&mut view))
            .collect()
    }

    /// The values of a variable short field.
    #[must_use]
    pub fn shorts(&self, name: &str) -> Option<Vec<u16>> {
        let (mut view, count) = self.variable(name, DataType::Short)?;
        (0..count).map(|_| view.u16_be()).collect()
    }

    /// The value of a scalar integer field.
    #[must_use]
    pub fn integer(&self, name: &str) -> Option<u32> {
        self.scalar(name, DataType::Integer)?.u32_be()
    }

    /// The value of a scalar byte field.
    #[must_use]
    pub fn byte(&self, name: &str) -> Option<u8> {
        self.scalar(name, DataType::Byte)?.u8()
    }

    /// The value of a scalar character field.
    #[must_use]
    pub fn char(&self, name: &str) -> Option<u8> {
        self.scalar(name, DataType::Char)?.u8()
    }

    /// The value of a scalar real field.
    #[must_use]
    pub fn real(&self, name: &str) -> Option<f64> {
        Some(f64::from_bits(self.scalar(name, DataType::Real)?.u64_be()?))
    }

    /// Whether a scalar real field holds the null real.
    #[must_use]
    pub fn is_null(&self, name: &str) -> Option<bool> {
        let mut view = self.scalar(name, DataType::Real)?;
        Some(view.take(NULL_REAL.len())? == NULL_REAL)
    }

    /// Whether every component of a scalar vector field holds the null real.
    #[must_use]
    pub(crate) fn is_null_vector(&self, name: &str) -> Option<bool> {
        let mut view = self.scalar(name, DataType::Vector)?;
        for _ in 0..3 {
            if view.take(NULL_REAL.len())? != NULL_REAL {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The value of a scalar vector field.
    #[must_use]
    pub fn vector(&self, name: &str) -> Option<[f64; 3]> {
        let mut view = self.scalar(name, DataType::Vector)?;
        let mut out = [0.0; 3];
        for value in &mut out {
            *value = f64::from_bits(view.u64_be()?);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests;
