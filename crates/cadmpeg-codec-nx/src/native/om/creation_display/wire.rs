// SPDX-License-Identifier: Apache-2.0
//! Flat native fields projected from the complete creation-display row.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::column_row::wire::{
    build_index_row, build_linked_row, build_target_row, IndexRowQuad, LinkedRowEncodingWire,
    TargetRowEncodingWire,
};
use super::{
    Deserialize, RmCreationDisplayDataEncoding, RmCreationDisplayDataRelation, Serialize,
    CLASS_NAME,
};

#[derive(Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RmCreationDisplayDataEncodingWire {
    Index {
        flag: u8,
        indices: [u32; 4],
        raw_indices: [NativeBytes<Vec<u8>>; 4],
        index_source_offsets: [u64; 4],
    },
    Linked {
        #[serde(flatten)]
        fields: LinkedRowEncodingWire<NativeBytes<Vec<u8>>>,
    },
    Target {
        #[serde(flatten)]
        fields: TargetRowEncodingWire<NativeBytes<Vec<u8>>>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) struct RmCreationDisplayDataRelationWire {
    id: String,
    ordinal: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_index"
    )]
    first_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_raw_first_index"
    )]
    raw_first_index: Option<NativeBytes<Vec<u8>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_index_source_offset"
    )]
    first_index_source_offset: Option<u64>,
    class_name: String,
    class_definition: String,
    encoding: RmCreationDisplayDataEncodingWire,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_object_id"
    )]
    target_object_id: Option<String>,
    source_entry: String,
    source_offset: u64,
}

#[cfg(test)]
impl From<RmCreationDisplayDataRelation> for RmCreationDisplayDataRelationWire {
    fn from(value: RmCreationDisplayDataRelation) -> Self {
        let source_offset = value.encoding.offset();
        let (first_index, raw_first_index, first_index_source_offset, encoding, target_object_id) =
            match value.encoding {
                RmCreationDisplayDataEncoding::Index(row) => {
                    let (indices, raw_indices, index_source_offsets) =
                        super::super::column_row::wire::index_columns(&row.indices(), |atom| {
                            atom.raw().to_vec().into()
                        });
                    let first = row.first_index();
                    let (first_index, raw_first_index, first_index_source_offset) =
                        super::super::column_row::wire::atom_triple(
                            first.atom,
                            first.offset,
                            |atom| atom.raw().to_vec(),
                        );
                    (
                        Some(first_index),
                        Some(raw_first_index),
                        Some(first_index_source_offset),
                        RmCreationDisplayDataEncodingWire::Index {
                            indices,
                            raw_indices,
                            index_source_offsets,
                            flag: u8::from(row.flag()),
                        },
                        None,
                    )
                }
                RmCreationDisplayDataEncoding::Linked {
                    row,
                    target_object_id,
                } => {
                    let first = row.first_index();
                    let (first_index, raw_first_index, first_index_source_offset) =
                        super::super::column_row::wire::atom_triple(
                            first.atom,
                            first.offset,
                            |atom| atom.raw().to_vec(),
                        );
                    (
                        Some(first_index),
                        Some(raw_first_index),
                        Some(first_index_source_offset),
                        RmCreationDisplayDataEncodingWire::Linked {
                            fields: LinkedRowEncodingWire::from_owned(&row),
                        },
                        target_object_id,
                    )
                }
                RmCreationDisplayDataEncoding::Target {
                    row,
                    target_object_id,
                } => (
                    None,
                    None,
                    None,
                    RmCreationDisplayDataEncodingWire::Target {
                        fields: TargetRowEncodingWire::from_owned(&row),
                    },
                    target_object_id,
                ),
            };
        Self {
            id: value.id,
            ordinal: value.ordinal,
            first_index,
            raw_first_index: (raw_first_index).map(Into::into),
            first_index_source_offset,
            class_name: CLASS_NAME.to_owned(),
            class_definition: value.class_definition,
            encoding,
            target_object_id,
            source_entry: value.source_entry,
            source_offset,
        }
    }
}

impl TryFrom<RmCreationDisplayDataRelationWire> for RmCreationDisplayDataRelation {
    type Error = String;
    fn try_from(wire: RmCreationDisplayDataRelationWire) -> Result<Self, Self::Error> {
        if wire.class_name != CLASS_NAME {
            return Err("class_name must be UGS::RM_creation_display_data".into());
        }
        let encoding = match (
            wire.encoding,
            wire.first_index,
            wire.raw_first_index,
            wire.first_index_source_offset,
            wire.target_object_id,
        ) {
            (
                RmCreationDisplayDataEncodingWire::Index {
                    indices,
                    raw_indices,
                    index_source_offsets,
                    flag,
                },
                Some(first_index),
                Some(raw_first_index),
                Some(first_index_source_offset),
                None,
            ) => {
                let row = build_index_row(
                    (first_index, &raw_first_index, first_index_source_offset),
                    flag,
                    IndexRowQuad {
                        indices: &indices,
                        raw: &raw_indices,
                        offsets: index_source_offsets,
                    },
                    [(), (), (), ()],
                    wire.source_offset,
                )?;
                RmCreationDisplayDataEncoding::Index(row)
            }
            (
                RmCreationDisplayDataEncodingWire::Linked { fields },
                Some(first_index),
                Some(raw_first_index),
                Some(first_index_source_offset),
                target_object_id,
            ) => {
                let row = build_linked_row(
                    (
                        first_index,
                        &raw_first_index,
                        "first_index/raw_first_index",
                        first_index_source_offset,
                    ),
                    fields.discriminator,
                    fields.flag,
                    (&fields.target, fields.mode),
                    ((), [(), (), ()]),
                    wire.source_offset,
                    "source_offset",
                )?;
                RmCreationDisplayDataEncoding::Linked {
                    row,
                    target_object_id,
                }
            }
            (
                RmCreationDisplayDataEncodingWire::Target { fields },
                None,
                None,
                None,
                target_object_id,
            ) => {
                let row = build_target_row(
                    &fields.target,
                    fields.mode,
                    ((), [(), (), ()]),
                    wire.source_offset,
                    "source_offset",
                )?;
                RmCreationDisplayDataEncoding::Target {
                    row,
                    target_object_id,
                }
            }
            _ => {
                return Err(
                    "first_index/raw_first_index/first_index_source_offset/target_object_id: \
                 incompatible row family"
                        .into(),
                )
            }
        };
        Ok(Self {
            id: wire.id,
            ordinal: wire.ordinal,
            class_definition: wire.class_definition,
            encoding,
            source_entry: wire.source_entry,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::RmCreationDisplayDataRelation;
    use crate::test_support::test_wire::assert_rejects_edit;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn creation_display_rejects_fields_inconsistent_with_its_row() {
        let wire = cadmpeg_core::json!({
            "id": "creation", "ordinal": 0,
            "first_index": 1, "raw_first_index": "8001",
            "first_index_source_offset": 8,
            "class_name": "UGS::RM_creation_display_data", "class_definition": "class",
            "encoding": { "kind": "index", "flag": 3,
                "indices": [2, 3, 4, 5], "raw_indices": ["02","03","04","05"],
                "index_source_offsets": [13, 14, 15, 16] },
            "source_entry": "entry", "source_offset": 5
        });
        let row: RmCreationDisplayDataRelation = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(row).unwrap(), wire);
        for (field, value) in [
            ("class_name", cadmpeg_core::json!("other")),
            ("target_object_id", cadmpeg_core::json!("object")),
            ("first_index_source_offset", cadmpeg_core::json!(9)),
            ("source_offset", cadmpeg_core::json!(u64::MAX)),
        ] {
            assert!(
                json::from_value::<RmCreationDisplayDataRelation>(with_member(&wire, field, value))
                    .unwrap_err()
                    .to_string()
                    .contains(field)
            );
        }
        for index in 0..4 {
            let mut invalid = wire.clone();
            invalid["encoding"]["index_source_offsets"][index] = 99.into();
            assert!(json::from_value::<RmCreationDisplayDataRelation>(invalid)
                .unwrap_err()
                .to_string()
                .contains("index_source_offsets"));
        }
    }
    #[test]
    fn creation_display_relations_keep_all_three_wire_forms() {
        let encodings = [
            r#"{"kind":"index","flag":3,"indices":[2,3,4,5],"raw_indices":["02","03","04","05"],"index_source_offsets":[13,14,15,16]}"#,
            r#"{"kind":"linked","discriminator":22,"target_index":2,"raw_target_index":"02","target_index_source_offset":12,"indices":[3,4,5],"raw_indices":["03","04","05"],"index_source_offsets":[17,18,19],"flag":3,"mode":4}"#,
            r#"{"kind":"target","target_index":2,"raw_target_index":"02","target_index_source_offset":10,"indices":[3,4,5],"raw_indices":["03","04","05"],"index_source_offsets":[15,16,17],"mode":7}"#,
        ];
        for (ordinal, encoding) in encodings.into_iter().enumerate() {
            let first = match ordinal {
                0 => r#","first_index":1,"raw_first_index":"8001","first_index_source_offset":8"#,
                1 => r#","first_index":1,"raw_first_index":"8001","first_index_source_offset":7"#,
                _ => "",
            };
            let json = format!(
                r#"{{"id":"relation","ordinal":0{first},"class_name":"UGS::RM_creation_display_data","class_definition":"definition","encoding":{encoding},"source_entry":"entry","source_offset":5}}"#
            );
            let relation: RmCreationDisplayDataRelation = serde_json::from_str(&json).unwrap();
            assert_eq!(json::to_string(&relation).unwrap(), json);
            assert_rejects_edit::<RmCreationDisplayDataRelation>(
                &json,
                "/encoding/raw_indices/0",
                cadmpeg_core::json!("ff"),
                "raw_indices",
            );
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_first_index, u32, "first_index");
cadmpeg_core::named_optional_field!(
    deserialize_raw_first_index,
    cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    "raw_first_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_first_index_source_offset,
    u64,
    "first_index_source_offset"
);
cadmpeg_core::named_optional_field!(deserialize_target_object_id, String, "target_object_id");
