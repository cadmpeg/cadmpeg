// SPDX-License-Identifier: Apache-2.0
//! A generated design that holds the records of a test and a timeline with one
//! scope.

use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::timeline_fixture::{append_timeline_of, TIMELINE_TYPE};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_utf16, push_reference_u64};
use cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID;

const BASE_GUID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

pub(crate) struct RecordArchive {
    bulk: Vec<u8>,
    primary: Vec<(u64, u64)>,
    secondary: Vec<(u64, u64)>,
    common_types: usize,
    types: Vec<(&'static str, u32, Vec<u64>)>,
    bases: Vec<(&'static str, &'static str)>,
}

impl RecordArchive {
    pub(crate) fn new() -> Self {
        let (bulk, primary) = generated_design_bulkstream();
        Self {
            bulk,
            primary,
            secondary: Vec::new(),
            common_types: generated_design_types(GeneratedDesignMetastreamVariant::Base).len(),
            types: Vec::new(),
            bases: Vec::new(),
        }
    }

    pub(crate) fn derive(&mut self, guid: &'static str, base: &'static str) {
        self.bases.push((guid, base));
    }

    pub(crate) fn class(&mut self, guid: &'static str, version: u32, records: &[u32]) -> [u8; 3] {
        let row = self
            .types
            .iter()
            .position(|row| (row.0, row.1) == (guid, version))
            .unwrap_or_else(|| {
                self.types.push((guid, version, Vec::new()));
                self.types.len() - 1
            });
        self.types[row]
            .2
            .extend(records.iter().map(|record| u64::from(*record)));
        let tag = (256 + self.common_types + 1 + row).to_string();
        tag.as_bytes().try_into().expect("a three-digit class tag")
    }

    fn offset(&self) -> u64 {
        u64::try_from(self.bulk.len()).expect("record offset")
    }

    pub(crate) fn append_unpaired(
        &mut self,
        (guid, version): (&'static str, u32),
        record: u32,
        body: &[u8],
    ) {
        let class_tag = self.class(guid, version, &[record]);
        self.primary.push((u64::from(record), self.offset()));
        indexed_header(&mut self.bulk, class_tag, record);
        self.bulk.extend_from_slice(body);
    }

    pub(crate) fn append(
        &mut self,
        class: (&'static str, u32),
        record: u32,
        body: &[u8],
        tail: &[u8],
    ) {
        self.append_unpaired(class, record, body);
        let paired_tag = self.class(DATA_MODEL_BASE_TYPE_GUID, 0, &[]);
        self.secondary.push((u64::from(record), self.offset()));
        indexed_header(&mut self.bulk, paired_tag, record);
        self.bulk.extend_from_slice(tail);
    }

    pub(crate) fn append_scope(
        &mut self,
        class: (&'static str, u32),
        record: u32,
        body: &[u8],
        references: &[u32],
        kind: &str,
    ) {
        let mut scope = body.to_vec();
        lp_utf16(&mut scope, "00000000-0000-0000-0000-000000000000");
        scope.extend_from_slice(&[0; 3]);
        let count = u32::try_from(references.len()).expect("reference count");
        scope.extend_from_slice(&count.to_le_bytes());
        for reference in references {
            push_reference_u64(&mut scope, u64::from(*reference));
        }
        scope.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut scope, kind);
        scope.extend_from_slice(&1_u32.to_le_bytes());
        scope.extend_from_slice(&[0; 74]);
        self.append(class, record, &scope, &[]);
    }

    pub(crate) fn finish(self, smbh: &[u8], scope: u32) -> Vec<u8> {
        self.finish_items(smbh, &[scope])
    }

    pub(crate) fn finish_items(mut self, smbh: &[u8], items: &[u32]) -> Vec<u8> {
        let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
        let items = items.iter().copied().map(u64::from).collect::<Vec<_>>();
        append_timeline_of(&mut self.bulk, &mut self.primary, types.len(), &items);
        types.push(TIMELINE_TYPE);
        let mut rows: Vec<(&str, &str, u32, &str, &[u64])> = types;
        for (guid, version, records) in &self.types {
            let base = self.bases.iter().find(|(derived, _)| derived == guid);
            let base = base.map_or(BASE_GUID, |(_, base)| *base);
            rows.push((guid, base, *version, "Fusion", records));
        }
        let metastream = with_secondary_records(
            design_metastream_with_records(&rows, &self.primary),
            &self.secondary,
        );
        f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            smbh,
            &[],
            &self.bulk,
            &metastream,
        )
    }
}

/// `metastream`, a generated segment without a secondary record index, with
/// the index `records`.
pub(crate) fn with_secondary_records(mut metastream: Vec<u8>, records: &[(u64, u64)]) -> Vec<u8> {
    // The segment ends with the count of its secondary index and 16 bytes.
    let count_at = metastream.len() - 20;
    assert_eq!(metastream.split_off(count_at), [0; 20]);
    let count = u32::try_from(records.len()).expect("secondary count");
    metastream.extend_from_slice(&count.to_le_bytes());
    for (record, offset) in records {
        metastream.extend_from_slice(&record.to_le_bytes());
        metastream.extend_from_slice(&offset.to_le_bytes());
    }
    metastream.extend_from_slice(&[0; 16]);
    metastream
}
