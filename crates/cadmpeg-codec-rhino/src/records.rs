// SPDX-License-Identifier: Apache-2.0
//! The framed records and tables of a chunked archive.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_ir::ids::{IdentityKey, UnknownId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) typecode: u32,
    pub(crate) range: std::ops::Range<usize>,
    form: RecordBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordBody {
    Short(i64),
    Long(std::ops::Range<usize>),
}

impl Record {
    pub(crate) fn short(typecode: u32, range: std::ops::Range<usize>, value: i64) -> Self {
        Self {
            typecode,
            range,
            form: RecordBody::Short(value),
        }
    }

    pub(crate) fn long(
        typecode: u32,
        range: std::ops::Range<usize>,
        body: std::ops::Range<usize>,
    ) -> Self {
        Self {
            typecode,
            range,
            form: RecordBody::Long(body),
        }
    }

    pub(crate) fn from_chunk(chunk: &crate::chunks::Chunk) -> Self {
        match chunk.short_value() {
            Some(value) => Self::short(chunk.typecode, chunk.range(), value),
            None => Self::long(chunk.typecode, chunk.range(), chunk.body()),
        }
    }

    pub(crate) fn body(&self) -> std::ops::Range<usize> {
        match &self.form {
            RecordBody::Short(_) => self.range.end..self.range.end,
            RecordBody::Long(body) => body.clone(),
        }
    }

    pub(crate) fn is_short(&self) -> bool {
        matches!(self.form, RecordBody::Short(_))
    }

    pub(crate) fn short_value(&self) -> Option<i64> {
        match self.form {
            RecordBody::Short(value) => Some(value),
            RecordBody::Long(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpaqueRecord {
    pub(crate) table_typecode: u32,
    pub(crate) record: Record,
}

impl OpaqueRecord {
    pub(crate) fn id(&self) -> UnknownId {
        opaque_record_id(self.table_typecode, &self.record)
    }
}

pub(crate) fn opaque_record_id(table_typecode: u32, record: &Record) -> UnknownId {
    let table_key = table_typecode.to_be_bytes();
    let record_key = record.typecode.to_be_bytes();
    let offset_key = (cadmpeg_core::decode::u64_from_index(record.range.start)).to_be_bytes();
    let key = IdentityKey::hex_byte(table_key[0])
        .with_hex_bytes(&table_key[1..])
        .dash(IdentityKey::hex_byte(record_key[0]).with_hex_bytes(&record_key[1..]))
        .dash(IdentityKey::hex_byte(offset_key[0]).with_hex_bytes(&offset_key[1..]));
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "opaque", "record"),
        key,
    )
}

pub(crate) fn object_record_id(source_order: usize) -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "record"),
        IdentityKey::zero_padded(cadmpeg_core::decode::u64_from_index(source_order), 6),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
    pub(crate) typecode: u32,
    range: std::ops::Range<usize>,
    body: std::ops::Range<usize>,
    framing: NonZeroU32,
    pub(crate) records: Vec<Record>,
    pub(crate) record_count: usize,
    pub(crate) object_typecodes: BTreeMap<u32, usize>,
}

impl Table {
    pub(crate) fn new(
        typecode: u32,
        range: std::ops::Range<usize>,
        body: std::ops::Range<usize>,
        records: Vec<Record>,
        record_count: usize,
        object_typecodes: BTreeMap<u32, usize>,
    ) -> Option<Self> {
        (body.start <= body.end && body.start >= range.start && body.end <= range.end)
            .then_some(())?;
        let framing = range.len().checked_sub(body.len())?;
        let framing = NonZeroU32::new(u32::try_from(framing).ok()?)?;
        Some(Self {
            typecode,
            range,
            body,
            framing,
            records,
            record_count,
            object_typecodes,
        })
    }

    pub(crate) fn range(&self) -> &std::ops::Range<usize> {
        &self.range
    }

    pub(crate) fn body_bytes<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        data.get(self.body.clone())
    }

    pub(crate) fn body(&self) -> &std::ops::Range<usize> {
        &self.body
    }

    pub(crate) fn framing(&self) -> NonZeroU32 {
        self.framing
    }
}
