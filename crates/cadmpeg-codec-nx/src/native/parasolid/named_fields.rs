// SPDX-License-Identifier: Apache-2.0
//! Paired field names and value-record identities on the unchanged wire.

use super::ParasolidAttributeFieldNames;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct NamedField {
    pub(in crate::native) value_record: String,
    pub(in crate::native) name: String,
}

#[derive(Clone, Deserialize)]
pub(super) struct FieldNamesWire {
    id: String,
    stream_ordinal: u32,
    attribute_definition: String,
    field_names_record: String,
    value_records: Vec<String>,
    names: Vec<String>,
}

struct FieldColumn<'a, F>(&'a [NamedField], F);

impl<'a, T: Serialize + 'a, F: Fn(&'a NamedField) -> &'a T> Serialize for FieldColumn<'a, F> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|field| (self.1)(field)))
    }
}

struct NamedFieldColumns<'a>(&'a [NamedField]);

impl Serialize for NamedFieldColumns<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(
            "value_records",
            &FieldColumn(self.0, |field: &NamedField| &field.value_record),
        )?;
        map.serialize_entry(
            "names",
            &FieldColumn(self.0, |field: &NamedField| &field.name),
        )?;
        map.end()
    }
}

impl Serialize for ParasolidAttributeFieldNames {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct View<'a> {
            id: &'a str,
            stream_ordinal: u32,
            attribute_definition: &'a str,
            field_names_record: &'a str,
            #[serde(flatten)]
            fields: NamedFieldColumns<'a>,
        }
        View {
            id: &self.id,
            stream_ordinal: self.stream_ordinal,
            attribute_definition: &self.attribute_definition,
            field_names_record: &self.field_names_record,
            fields: NamedFieldColumns(&self.fields),
        }
        .serialize(serializer)
    }
}

impl TryFrom<FieldNamesWire> for ParasolidAttributeFieldNames {
    type Error = &'static str;
    fn try_from(wire: FieldNamesWire) -> Result<Self, Self::Error> {
        if wire.value_records.len() != wire.names.len() {
            return Err("value_records/names: must have equal lengths");
        }
        Ok(Self {
            id: wire.id,
            stream_ordinal: wire.stream_ordinal,
            attribute_definition: wire.attribute_definition,
            field_names_record: wire.field_names_record,
            fields: wire
                .value_records
                .into_iter()
                .zip(wire.names)
                .map(|(value_record, name)| NamedField { value_record, name })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::ParasolidAttributeFieldNames;
    use crate::test_support::test_wire::assert_canonical_wire;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn field_name_wire_preserves_pairs_empty_names_and_empty_lists() {
        for (records, names) in [("[]", "[]"), (r#"["record-a","record-b"]"#, r#"["","μ"]"#)] {
            let json = format!(
                r#"{{"id":"relation","stream_ordinal":3,"attribute_definition":"definition","field_names_record":"list","value_records":{records},"names":{names}}}"#
            );
            let relation: ParasolidAttributeFieldNames = assert_canonical_wire(&json);
            for field in ["value_records", "names"] {
                let mut wire = json::to_value(&relation).unwrap();
                wire[field].as_array_mut().unwrap().push("extra".into());
                let error = json::from_value::<ParasolidAttributeFieldNames>(wire).unwrap_err();
                assert!(error.to_string().contains("value_records/names"));
            }
        }
    }
}
