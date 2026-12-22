// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a parameter scope with
//! parameter owners and construction groups.

use super::streams_fixture::{
    append_companion, append_owner, design_metastream_with_records, generated_design_bulkstream,
    generated_design_types, GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

/// The record of the scope.
pub(crate) const SCOPE: u32 = 1400;
const BASE_TYPE: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const GROUP_TYPE: &str = "00000000-0000-0000-0000-000000001500";
const OWNER_TYPE: &str = "00000000-0000-0000-0000-000000001200";
const PARAMETER_TYPE: &str = "00000000-0000-0000-0000-000000001201";
const COMPANION_TYPE: &str = "00000000-0000-0000-0000-000000001202";
const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
/// The type and the base type of a feature timeline, and the record of the
/// one that the design holds.
const TIMELINE_TYPE: [&str; 2] = [
    "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
    "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
];
const TIMELINE: u64 = 35;

/// The records of the design around its scope.
pub(crate) struct ScopeStream {
    bytes: Vec<u8>,
    records: Vec<(u64, u64)>,
    first_class: usize,
    /// The types that the design adds, and the records of each.
    types: Vec<(&'static str, Vec<u64>)>,
    references: Vec<u64>,
    local_ordinal: u32,
}

impl ScopeStream {
    pub(crate) fn new() -> Self {
        let (bytes, records) = generated_design_bulkstream();
        Self {
            bytes,
            records,
            first_class: 256
                + generated_design_types(GeneratedDesignMetastreamVariant::BaseFeature).len(),
            types: Vec::new(),
            references: Vec::new(),
            local_ordinal: 0,
        }
    }

    /// The class tag of the type `guid`, which registers `record`.
    fn register(&mut self, guid: &'static str, record: u32) -> [u8; 3] {
        let row = self.types.iter().position(|(row, _)| *row == guid);
        let row = row.unwrap_or_else(|| {
            self.types.push((guid, Vec::new()));
            self.types.len() - 1
        });
        self.types[row].1.push(u64::from(record));
        let class = (self.first_class + row).to_string();
        class.as_bytes().try_into().expect("class tag")
    }

    /// Append `body` as the record `record` of the type `guid`.
    pub(crate) fn append(&mut self, guid: &'static str, record: u32, body: &[u8]) {
        let class = self.register(guid, record);
        let offset = u64::try_from(self.bytes.len()).expect("record offset");
        self.records.push((u64::from(record), offset));
        indexed_header(&mut self.bytes, class, record);
        self.bytes.extend_from_slice(body);
    }

    /// Append `record` to the reference table of the scope.
    pub(crate) fn refer(&mut self, record: u32) {
        self.references.push(u64::from(record));
    }

    /// The owner `record` of a parameter with `role`, its parameter
    /// `record + 1` and its companion `record + 2`. `value` is in centimetres
    /// for a length, in radians for an angle, and plain without a `unit`.
    pub(crate) fn owner(&mut self, record: u32, role: &str, value: f64, unit: Option<&str>) {
        let (parameter, companion) = (record + 1, record + 2);
        let start = self.bytes.len();
        let class = self.register(OWNER_TYPE, record);
        append_owner(
            &mut self.bytes,
            &mut self.records,
            &class,
            [record, parameter, companion],
            SCOPE,
            self.local_ordinal,
        );
        self.local_ordinal += 1;
        self.bytes[start + 40..start + 48].copy_from_slice(&value.to_le_bytes());

        let expression = match unit {
            Some("mm") => format!("{} mm", value * 10.0),
            Some("deg") => format!("{} deg", value.to_degrees()),
            _ => value.to_string(),
        };
        let stored = crate::design::test_support::parameter_record(
            Some(record),
            &expression,
            role,
            unit,
            &format!("d{record}"),
            value,
        );
        self.append(PARAMETER_TYPE, parameter, &stored[11..]);

        let class = self.register(COMPANION_TYPE, companion);
        append_companion(
            &mut self.bytes,
            &mut self.records,
            &class,
            record,
            companion,
        );
        self.refer(record);
    }

    /// The construction group `record` of `role`, which names `member`.
    pub(crate) fn group(&mut self, record: u32, member: u32, role: u64) {
        let mut body = vec![0; 10];
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_reference_u64(&mut body, u64::from(member));
        body.extend_from_slice(&[0; 2]);
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&role.to_le_bytes());
        body.extend_from_slice(&[0; 10]);
        body.extend_from_slice(&1_u32.to_le_bytes());
        body.extend_from_slice(&1.0_f64.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes());
        push_reference_u64(&mut body, u64::from(record + 2));
        body.extend_from_slice(&[0; 2]);
        push_reference_u64(&mut body, u64::from(record + 1));
        body.push(0);
        push_reference_u64(&mut body, u64::from(SCOPE));
        self.append(GROUP_TYPE, record, &body);
        indexed_header(&mut self.bytes, *b"259", record);
        self.refer(record);
        self.refer(member);
    }

    /// An archive with the scope `name`, whose level has `controls` between
    /// its header and its null GUID.
    pub(crate) fn archive(mut self, smbh: &[u8], name: &str, controls: &[u8]) -> Vec<u8> {
        let mut types: Vec<(&str, &str, u32, &str, &[u64])> =
            generated_design_types(GeneratedDesignMetastreamVariant::BaseFeature);
        let scope_class = types
            .iter()
            .position(|row| row.4.contains(&u64::from(SCOPE)))
            .expect("the type table registers the scope");
        let scope_class = (256 + scope_class).to_string();
        let offset = u64::try_from(self.bytes.len()).expect("scope offset");
        self.records.push((u64::from(SCOPE), offset));
        let out = &mut self.bytes;
        indexed_header(
            out,
            scope_class.as_bytes().try_into().expect("class tag"),
            SCOPE,
        );
        out.extend_from_slice(controls);
        lp_utf16(out, NULL_GUID);
        out.extend_from_slice(&[0; 3]);
        let count = u32::try_from(self.references.len()).expect("reference count");
        out.extend_from_slice(&count.to_le_bytes());
        for reference in &self.references {
            push_reference_u64(out, *reference);
        }
        out.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(out, name);
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&[0; 74]);
        indexed_header(out, *b"261", SCOPE);
        for (guid, entities) in &self.types {
            types.push((guid, BASE_TYPE, 1, "Fusion", entities));
        }
        let timeline_class = (256 + types.len()).to_string();
        let offset = u64::try_from(self.bytes.len()).expect("timeline offset");
        self.records.push((TIMELINE, offset));
        let out = &mut self.bytes;
        lp_ascii(out, &timeline_class);
        out.extend_from_slice(&TIMELINE.to_le_bytes());
        lp_ascii(out, "Timeline");
        out.extend_from_slice(&[0, 0]);
        push_reference_u64(out, u64::from(SCOPE));
        out.extend_from_slice(&1_u32.to_le_bytes());
        push_reference_u64(out, u64::from(SCOPE));
        let [timeline, base] = TIMELINE_TYPE;
        types.push((timeline, base, 2, "Fusion", &[TIMELINE]));
        let metastream = design_metastream_with_records(&types, &self.records);
        f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            smbh,
            &[],
            &self.bytes,
            &metastream,
        )
    }
}
