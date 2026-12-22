// SPDX-License-Identifier: Apache-2.0
//! A generated design that holds the records of a test and a timeline with one
//! scope.

use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

const BASE_GUID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
/// The type of the paired header of a record.
const PAIRED_GUID: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";

/// The type row of a feature timeline at record 35.
const TIMELINE_TYPE: (&str, &str, u32, &str, &[u64]) = (
    "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
    "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
    2,
    "Fusion",
    &[35],
);

/// Append the feature timeline of [`TIMELINE_TYPE`], whose one item is the
/// scope at `item`. `type_ordinal` is the place of its row in the type table.
fn append_timeline(
    out: &mut Vec<u8>,
    records: &mut Vec<(u64, u64)>,
    type_ordinal: usize,
    item: u64,
) {
    let offset = u64::try_from(out.len()).expect("synthetic timeline offset");
    records.push((35, offset));
    lp_ascii(out, &(256 + type_ordinal).to_string());
    out.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(out, "Timeline");
    out.extend_from_slice(&[0, 0]);
    push_reference_u64(out, item);
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(out, item);
}

/// The records of a generated design after the common ones, with the type row
/// of each.
pub(crate) struct RecordArchive {
    bulk: Vec<u8>,
    primary: Vec<(u64, u64)>,
    secondary: Vec<(u64, u64)>,
    common_types: usize,
    types: Vec<(&'static str, u32, Vec<u64>)>,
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
        }
    }

    /// Register `records` under a type and return its class tag.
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
        // The timeline type stands between the common types and these.
        let tag = (256 + self.common_types + 1 + row).to_string();
        tag.as_bytes().try_into().expect("a three-digit class tag")
    }

    /// The offset of the next record of the `BulkStream`.
    fn offset(&self) -> u64 {
        u64::try_from(self.bulk.len()).expect("record offset")
    }

    /// Append the record `record` of a type that has no paired header.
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

    /// Append the record `record` of a type: its header, `body`, its paired
    /// header, and `tail`.
    pub(crate) fn append(
        &mut self,
        class: (&'static str, u32),
        record: u32,
        body: &[u8],
        tail: &[u8],
    ) {
        self.append_unpaired(class, record, body);
        let paired_tag = self.class(PAIRED_GUID, 0, &[]);
        self.secondary.push((u64::from(record), self.offset()));
        indexed_header(&mut self.bulk, paired_tag, record);
        self.bulk.extend_from_slice(tail);
    }

    /// Append the scope `record` of the kind `kind`, whose frame starts with
    /// `body` and names `references` in its reference table.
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

    /// The archive of the records, with a timeline whose one item is `scope`.
    pub(crate) fn finish(mut self, smbh: &[u8], scope: u32) -> Vec<u8> {
        let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
        append_timeline(
            &mut self.bulk,
            &mut self.primary,
            types.len(),
            u64::from(scope),
        );
        types.push(TIMELINE_TYPE);
        let mut rows: Vec<(&str, &str, u32, &str, &[u64])> = types;
        for (guid, version, records) in &self.types {
            rows.push((guid, BASE_GUID, *version, "Fusion", records));
        }
        let mut metastream = design_metastream_with_records(&rows, &self.primary);
        // The segment ends with the count of its secondary index and 16 bytes.
        let count_at = metastream.len() - 20;
        assert_eq!(metastream.split_off(count_at), [0; 20]);
        let count = u32::try_from(self.secondary.len()).expect("secondary count");
        metastream.extend_from_slice(&count.to_le_bytes());
        for (record, offset) in &self.secondary {
            metastream.extend_from_slice(&record.to_le_bytes());
            metastream.extend_from_slice(&offset.to_le_bytes());
        }
        metastream.extend_from_slice(&[0; 16]);
        f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            smbh,
            &[],
            &self.bulk,
            &metastream,
        )
    }
}
