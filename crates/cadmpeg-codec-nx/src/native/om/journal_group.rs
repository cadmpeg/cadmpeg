// SPDX-License-Identifier: Apache-2.0
//! Native state-journal group metadata and flat wire admission.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{OmOperationStateRecord, StateFrameWire};
use crate::om::journal_group::JournalGroup;
use crate::om::state_journal::JournalRow;
use serde::{Deserialize, Serialize};

pub(in crate::native) type OmOperationStateJournalGroup = OmOperationStateRecord<JournalGroup>;

struct JournalRows<'a>(&'a JournalGroup);

impl Serialize for JournalRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.rows().iter())
    }
}

#[derive(Serialize)]
pub(crate) struct JournalGroupFieldsRef<'a> {
    selector: NativeBytes<[u8; 2]>,
    rows: JournalRows<'a>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct JournalGroupFieldsWire {
    selector: NativeBytes<[u8; 2]>,
    rows: Vec<JournalRow>,
}

impl StateFrameWire for JournalGroup {
    type Ref<'a> = JournalGroupFieldsRef<'a>;
    type Wire = JournalGroupFieldsWire;
    const END_OFFSET_ERR: &'static str = "end_offset: disagrees with final journal row";

    fn offset(&self) -> u64 {
        self.offset()
    }

    fn end_offset(&self) -> u64 {
        self.end_offset()
    }

    fn as_ref_wire(&self) -> Self::Ref<'_> {
        JournalGroupFieldsRef {
            selector: self.selector().into(),
            rows: JournalRows(self),
        }
    }

    #[cfg(test)]
    fn into_wire(self) -> Self::Wire {
        JournalGroupFieldsWire {
            selector: self.selector().into(),
            rows: self.rows().iter().copied().collect(),
        }
    }

    fn from_wire(source_offset: u64, wire: Self::Wire) -> Result<Self, String> {
        Self::new(*wire.selector, source_offset, wire.rows).map_err(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::OmOperationStateJournalGroup;
    use crate::test_support::test_wire::assert_borrowed_matches_owned;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn journal_group_wire_preserves_both_header_widths() {
        for start in [4u64, 5] {
            let end = start + 11;
            let json = format!(
                r#"{{"id":"group","section_link":"section","ordinal":0,"selector":"0102","rows":[{{"timestamp":0,"value_marker":160,"value":0,"raw_value":"a00000","schema_id":0,"raw_schema_id":"01","state_ordinal":0,"raw_state_ordinal":"01","closing_number":18,"raw_closing_number":"13","source_offset":{start},"end_offset":{end}}}],"source_entry":"om","source_offset":0,"end_offset":{end}}}"#
            );
            let group: OmOperationStateJournalGroup = serde_json::from_str(&json).unwrap();
            assert_eq!(json::to_string(&group).unwrap(), json);
            assert_borrowed_matches_owned::<
                _,
                super::super::OmStateRecordWire<super::JournalGroupFieldsWire>,
            >(&group);
            let wire: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert!(
                json::from_value::<OmOperationStateJournalGroup>(with_member(
                    &wire,
                    "rows",
                    cadmpeg_core::json!([])
                ))
                .unwrap_err()
                .to_string()
                .contains("rows")
            );
            assert!(
                json::from_value::<OmOperationStateJournalGroup>(with_member(
                    &wire,
                    "source_offset",
                    start.into()
                ))
                .unwrap_err()
                .to_string()
                .contains("source_offset")
            );
            assert!(
                json::from_value::<OmOperationStateJournalGroup>(with_member(
                    &wire,
                    "end_offset",
                    (end + 1).into()
                ))
                .unwrap_err()
                .to_string()
                .contains("end_offset")
            );
            let mut gap = wire;
            let mut second = gap["rows"][0].clone();
            second["source_offset"] = (end + 1).into();
            second["end_offset"] = (end + 12).into();
            gap["rows"].as_array_mut().unwrap().push(second);
            gap["end_offset"] = (end + 12).into();
            assert!(json::from_value::<OmOperationStateJournalGroup>(gap)
                .unwrap_err()
                .to_string()
                .contains("rows.source_offset"));
        }
    }
}
