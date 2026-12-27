// SPDX-License-Identifier: Apache-2.0
//! The records of one assembly segment, found by ordinal or by reference.

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use crate::records::RseRecordFrame;
use crate::rse::RecordReferenceTargets;

#[derive(Debug, Clone, Copy)]
pub(crate) struct StoredRecord<'a> {
    pub(crate) ordinal: u32,
    pub(crate) type_id: [u8; 16],
    pub(crate) payload: View<'a>,
}

impl<'a> From<&RseRecordFrame<'a>> for StoredRecord<'a> {
    fn from(frame: &RseRecordFrame<'a>) -> Self {
        Self {
            ordinal: frame.ordinal,
            type_id: frame.type_id,
            payload: frame.payload,
        }
    }
}

pub(crate) struct SegmentRecords<'a> {
    pub(crate) token: String,
    targets: RecordReferenceTargets,
    pub(crate) by_ordinal: HashMap<u32, StoredRecord<'a>>,
}

impl<'a> SegmentRecords<'a> {
    pub(crate) fn new(
        token: &str,
        version: u8,
        records: impl IntoIterator<Item = impl Into<StoredRecord<'a>>>,
    ) -> Self {
        let records: Vec<StoredRecord<'a>> = records.into_iter().map(Into::into).collect();
        let mut targets = RecordReferenceTargets::default();
        targets.add_segment(token, version, records.iter().map(|record| record.ordinal));
        Self {
            token: token.to_owned(),
            targets,
            by_ordinal: records
                .into_iter()
                .map(|record| (record.ordinal, record))
                .collect(),
        }
    }

    pub(crate) fn resolve(&self, reference: u32) -> Option<u32> {
        self.targets.resolve(&self.token, reference)
    }
}
