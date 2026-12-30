// SPDX-License-Identifier: Apache-2.0
//! Named references owned by complete pattern payloads and extrusion profiles.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use super::construction_records::unique_offset_data_block_id;
use super::{
    construction_payload_frames, FeatureConstructionPayload, FeatureExtrudeConstructionProfile,
};
use crate::container::Container;
use crate::om::named_target::NamedTargetReference;
use cadmpeg_core::printable::PrintableString;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(
    tag = "construction_kind",
    content = "construction",
    rename_all = "snake_case"
)]
enum ConstructionOwner<S> {
    PatternPayload(S),
    ExtrudeProfile(S),
}

/// Complete named-target envelope; a shared target does not assign a seed role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "NamedTargetWire")]
pub(in crate::native) struct FeatureConstructionNamedTarget {
    id: String,
    operation_label: String,
    #[serde(flatten)]
    owner: ConstructionOwner<String>,
    ordinal: u32,
    value: PrintableString<String>,
    #[serde(flatten)]
    reference: NamedTargetReference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_block: Option<String>,
    payload_offset: u64,
    source_offsets: [u64; 3],
}

#[derive(Deserialize)]
struct NamedTargetWire {
    id: String,
    operation_label: String,
    #[serde(flatten)]
    owner: ConstructionOwner<String>,
    ordinal: u32,
    value: PrintableString<String>,
    #[serde(flatten)]
    reference: NamedTargetReference,
    #[serde(default, deserialize_with = "deserialize_data_block")]
    data_block: Option<String>,
    payload_offset: u64,
    source_offsets: [u64; 3],
}

cadmpeg_core::named_optional_field!(deserialize_data_block, String, "data_block");

impl TryFrom<NamedTargetWire> for FeatureConstructionNamedTarget {
    type Error = &'static str;

    fn try_from(wire: NamedTargetWire) -> Result<Self, Self::Error> {
        if wire.value.as_str().len() > 253 {
            return Err("value: must fit the one-byte canonical name length");
        }
        if wire.reference.value() == 0 && wire.data_block.is_some() {
            return Err("data_block: control index zero is not a target record");
        }
        let ref_len = u64::from(wire.reference.byte_len());
        let val_len = u64_from_index(wire.value.as_str().len());
        let span = 12_u64
            .checked_add(ref_len)
            .and_then(|len| len.checked_add(val_len))
            .ok_or("payload_offset: named-target span overflow")?;
        wire.payload_offset
            .checked_add(span)
            .ok_or("payload_offset: named-target span overflow")?;
        for offset in wire.source_offsets {
            offset
                .checked_add(1)
                .ok_or("source_offsets: marker span overflow")?;
        }
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            owner: wire.owner,
            ordinal: wire.ordinal,
            value: wire.value,
            reference: wire.reference,
            data_block: wire.data_block,
            payload_offset: wire.payload_offset,
            source_offsets: wire.source_offsets,
        })
    }
}

struct OwnerEntry {
    operation_label: String,
    data_blocks: Vec<String>,
}

pub(in crate::native) struct NamedTargetIndex {
    owners: BTreeMap<(&'static str, String), Option<OwnerEntry>>,
    blocks: BTreeMap<String, Option<(u64, u64)>>,
    column_blocks: BTreeMap<u64, Option<String>>,
}

impl NamedTargetIndex {
    pub(in crate::native) fn new(
        namespace: &cadmpeg_ir::native::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::native::NativeConvertError> {
        use cadmpeg_core::decode::insert_unique;
        use cadmpeg_ir::native::NativeConvertError;
        let mut owners = BTreeMap::new();
        for arena in [
            "feature_pattern_construction_payloads",
            "feature_extrude_construction_profiles",
        ] {
            for row in namespace.arenas().get(arena).map_or(&[][..], Vec::as_slice) {
                let fields = row.fields()?;
                let operation_label = fields
                    .get("operation_label")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned);
                let data_blocks = fields
                    .get("data_blocks")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .map(|item| {
                                item.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                                    NativeConvertError::InvalidCollection(
                                        "data_blocks must contain identities".into(),
                                    )
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?;
                let entry = match (operation_label, data_blocks) {
                    (Some(operation_label), Some(data_blocks)) => OwnerEntry {
                        operation_label,
                        data_blocks,
                    },
                    (None, _) => {
                        return Err(NativeConvertError::InvalidCollection(
                            "construction owner and named target must share an operation_label"
                                .into(),
                        ));
                    }
                    (_, None) => {
                        return Err(NativeConvertError::InvalidCollection(
                            "construction owner must retain ordered data_blocks".into(),
                        ));
                    }
                };
                insert_unique(&mut owners, (arena, row.id().to_owned()), entry);
            }
        }
        let mut blocks = BTreeMap::new();
        let mut column_blocks = BTreeMap::new();
        for row in namespace
            .arenas()
            .get("data_blocks")
            .map_or(&[][..], Vec::as_slice)
        {
            let fields = row.fields()?;
            let span = (
                fields
                    .get("source_offset")
                    .and_then(serde_json::Value::as_u64),
                fields.get("byte_len").and_then(serde_json::Value::as_u64),
            );
            let span = match span {
                (Some(source), Some(length)) => (source, length),
                _ => {
                    return Err(NativeConvertError::InvalidCollection(
                        "construction data block requires its physical span".into(),
                    ));
                }
            };
            insert_unique(&mut blocks, row.id().to_owned(), span);
            if fields.get("role").and_then(serde_json::Value::as_str) == Some("column") {
                if let Some(ordinal) = fields
                    .get("block_ordinal")
                    .and_then(serde_json::Value::as_u64)
                {
                    insert_unique(&mut column_blocks, ordinal, row.id().to_owned());
                }
            }
        }
        Ok(Self {
            owners,
            blocks,
            column_blocks,
        })
    }
}

impl FeatureConstructionNamedTarget {
    pub(in crate::native) fn validate_links(
        &self,
        index: &NamedTargetIndex,
    ) -> Result<(), cadmpeg_ir::native::NativeConvertError> {
        use cadmpeg_ir::native::NativeConvertError;
        let (arena, id) = match &self.owner {
            ConstructionOwner::PatternPayload(id) => ("feature_pattern_construction_payloads", id),
            ConstructionOwner::ExtrudeProfile(id) => ("feature_extrude_construction_profiles", id),
        };
        let owner = unique_entry(&index.owners, &(arena, id.clone()))?;
        if owner.operation_label != self.operation_label {
            return Err(NativeConvertError::InvalidCollection(
                "construction owner and named target must share an operation_label".into(),
            ));
        }
        let ref_len = u64::from(self.reference.byte_len());
        let second_marker = self.payload_offset.checked_add(5).ok_or_else(|| {
            NativeConvertError::InvalidCollection(
                "named-target envelope must fit its construction payload".into(),
            )
        })?;
        let third_marker = self
            .payload_offset
            .checked_add(7)
            .and_then(|offset| offset.checked_add(ref_len))
            .ok_or_else(|| {
                NativeConvertError::InvalidCollection(
                    "named-target envelope must fit its construction payload".into(),
                )
            })?;
        let markers = [self.payload_offset, second_marker, third_marker];
        let mut matched = [false; 3];
        let mut cursor = 0_u64;
        for id in &owner.data_blocks {
            let &(source, length) = unique_entry(&index.blocks, id)?;
            let end = cursor.checked_add(length).ok_or_else(|| {
                NativeConvertError::InvalidCollection("construction payload span overflow".into())
            })?;
            if source.checked_add(length).is_none() {
                return Err(NativeConvertError::InvalidCollection(
                    "construction data block span overflow".into(),
                ));
            }
            for (slot, marker) in markers.iter().enumerate() {
                let Some(delta) = marker.checked_sub(cursor) else {
                    continue;
                };
                if *marker >= end {
                    continue;
                }
                let expected = source.checked_add(delta).ok_or_else(|| {
                    NativeConvertError::InvalidCollection(
                        "construction data block span overflow".into(),
                    )
                })?;
                if self.source_offsets[slot] != expected {
                    return Err(NativeConvertError::InvalidCollection(
                        "source_offsets must follow the construction block order".into(),
                    ));
                }
                matched[slot] = true;
            }
            cursor = end;
        }
        let envelope_end = self
            .payload_offset
            .checked_add(12)
            .and_then(|offset| offset.checked_add(ref_len))
            .and_then(|offset| offset.checked_add(u64_from_index(self.value.as_str().len())))
            .ok_or_else(|| {
                NativeConvertError::InvalidCollection(
                    "named-target envelope must fit its construction payload".into(),
                )
            })?;
        if !matched.into_iter().all(|value| value) || envelope_end > cursor {
            return Err(NativeConvertError::InvalidCollection(
                "named-target envelope must fit its construction payload".into(),
            ));
        }
        if let Some(id) = &self.data_block {
            unique_entry(&index.blocks, id)?;
            if index
                .column_blocks
                .get(&u64::from(self.reference.value()))
                .and_then(Option::as_deref)
                != Some(id.as_str())
            {
                return Err(NativeConvertError::InvalidCollection(
                    "data_block must uniquely match the named target object_index across stores"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

fn unique_entry<'a, K: Ord + std::borrow::Borrow<Q>, Q: Ord + ?Sized, V>(
    map: &'a BTreeMap<K, Option<V>>,
    key: &Q,
) -> Result<&'a V, cadmpeg_ir::native::NativeConvertError> {
    use cadmpeg_ir::native::NativeConvertError;
    match map.get(key) {
        Some(Some(value)) => Ok(value),
        Some(None) => Err(NativeConvertError::InvalidCollection(
            "named-target reference is ambiguous".into(),
        )),
        None => Err(NativeConvertError::InvalidCollection(
            "named-target reference must select one native record".into(),
        )),
    }
}

pub(in crate::native) fn feature_construction_named_targets(
    _ctx: &DecodeContext<'_>,
    container: &Container,
    patterns: &[FeatureConstructionPayload],
    profiles: &[FeatureExtrudeConstructionProfile],
) -> Result<Vec<FeatureConstructionNamedTarget>, CodecError> {
    let indexed = container.indexed_om_sections();
    let owners = patterns
        .iter()
        .map(|payload| {
            (
                payload.id.as_str(),
                payload.operation_label.as_str(),
                ConstructionOwner::PatternPayload(payload.id.as_str()),
                payload.content.block_ids().collect::<Vec<_>>(),
            )
        })
        .chain(profiles.iter().map(|profile| {
            (
                profile.id.as_str(),
                profile.operation_label.as_str(),
                ConstructionOwner::ExtrudeProfile(profile.id.as_str()),
                profile
                    .references
                    .iter()
                    .map(|reference| &reference.data_block)
                    .collect::<Vec<_>>(),
            )
        }))
        .collect::<Vec<_>>();
    construction_payload_frames(
        container,
        &owners,
        |(_, _, _, blocks)| blocks.iter().copied(),
        |bytes| {
            crate::om::named_target::named_targets(bytes)
                .into_iter()
                .map(|parsed| {
                    (
                        parsed.offset,
                        parsed.reference_offset(),
                        parsed.name_offset(),
                        parsed.reference,
                        parsed.value.as_str().to_owned(),
                    )
                })
                .collect()
        },
        |(id, operation_label, owner, _),
         ordinal,
         (offset, reference_offset, name_offset, reference, value),
         joined| {
            let positions = [offset, reference_offset, name_offset].map(u64_from_index);
            let [Some(first), Some(reference_source), Some(name)] =
                positions.map(|pos| joined.source_offset(pos))
            else {
                return Ok(None);
            };
            let owner = match owner {
                ConstructionOwner::PatternPayload(value) => {
                    ConstructionOwner::PatternPayload((*value).to_owned())
                }
                ConstructionOwner::ExtrudeProfile(value) => {
                    ConstructionOwner::ExtrudeProfile((*value).to_owned())
                }
            };
            Ok(Some(FeatureConstructionNamedTarget {
                id: super::format_feature_child_id(id, "-named-target-", ordinal),
                operation_label: (*operation_label).to_owned(),
                owner,
                ordinal: u32::try_from(ordinal).map_err(|_| {
                    CodecError::malformed(format_args!(
                        "{} exceeds its local bound",
                        "NX named-target ordinal"
                    ))
                })?,
                value: PrintableString::new(value).map_err(CodecError::malformed)?,
                data_block: unique_offset_data_block_id(&indexed, reference.value()),
                reference,
                payload_offset: u64_from_index(offset),
                source_offsets: [first, reference_source, name],
            }))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::FeatureConstructionNamedTarget;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    const WIRE: &str = r#"{"id":"nx:test:target#0","operation_label":"nx:test:op#0","construction_kind":"pattern_payload","construction":"nx:test:payload#0","ordinal":0,"value":"Name","object_index":128,"raw_object_index":"8080","data_block":"nx:test:block#0","payload_offset":0,"source_offsets":[10,20,30]}"#;

    #[test]
    fn named_target_wire_preserves_canonical_reference_and_ownership() {
        let record: FeatureConstructionNamedTarget = serde_json::from_str(WIRE).unwrap();
        assert_eq!(
            json::to_value(record).unwrap(),
            serde_json::from_str::<serde_json::Value>(WIRE).unwrap()
        );
        for (field, value) in [
            ("raw_object_index", cadmpeg_core::json!("900080")),
            ("value", cadmpeg_core::json!("")),
            ("value", cadmpeg_core::json!("x".repeat(254))),
            ("payload_offset", cadmpeg_core::json!(u64::MAX)),
            ("source_offsets", cadmpeg_core::json!([10, 20, u64::MAX])),
            ("construction_kind", cadmpeg_core::json!("nx:test:other#0")),
        ] {
            let mut wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
            wire[field] = value;
            assert!(json::from_value::<FeatureConstructionNamedTarget>(wire).is_err());
        }
    }

    #[test]
    fn named_target_optional_block_uses_omission_instead_of_null() {
        let mut wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
        wire.as_object_mut().unwrap().remove("data_block");
        let record: FeatureConstructionNamedTarget = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(record).unwrap(), wire);
        wire["data_block"] = serde_json::Value::Null;
        assert!(json::from_value::<FeatureConstructionNamedTarget>(wire)
            .unwrap_err()
            .to_string()
            .contains("data_block: this key states a value"));
    }

    #[test]
    fn named_target_check_enforces_owner_block_order_and_target_identity() {
        crate::test_support::with_decode_context(|ctx| {
            let mut namespace = cadmpeg_ir::native::NativeNamespace::default();
            namespace.set_arena(ctx, "feature_pattern_construction_payloads", &[
                cadmpeg_core::json!({"id":"nx:test:payload#0","operation_label":"nx:test:op#0","data_blocks":["nx:test:first#0","nx:test:second#0"]}),
            ]).unwrap();
            namespace.set_arena(ctx, "data_blocks", &[
                cadmpeg_core::json!({"id":"nx:test:first#0","role":"column","block_ordinal":1,"source_offset":10,"byte_len":6}),
                cadmpeg_core::json!({"id":"nx:test:second#0","role":"column","block_ordinal":2,"source_offset":100,"byte_len":12}),
                cadmpeg_core::json!({"id":"nx:test:block#0","role":"column","block_ordinal":128,"source_offset":200,"byte_len":1}),
            ]).unwrap();
            let mut wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
            wire["source_offsets"] = cadmpeg_core::json!([10, 15, 103]);
            let record: FeatureConstructionNamedTarget = json::from_value(wire.clone()).unwrap();
            let index = super::NamedTargetIndex::new(&namespace).unwrap();
            record.validate_links(&index).unwrap();
            for (field, value) in [
                ("operation_label", cadmpeg_core::json!("nx:test:other#0")),
                ("source_offsets", cadmpeg_core::json!([10, 15, 19])),
                ("payload_offset", cadmpeg_core::json!(1)),
                ("data_block", cadmpeg_core::json!("nx:test:second#0")),
            ] {
                let record: FeatureConstructionNamedTarget =
                    json::from_value(with_member(&wire, field, value)).unwrap();
                assert!(record.validate_links(&index).is_err());
            }
            wire["object_index"] = cadmpeg_core::json!(0);
            wire["raw_object_index"] = cadmpeg_core::json!("00");
            assert!(json::from_value::<FeatureConstructionNamedTarget>(wire.clone()).is_err());
            wire.as_object_mut().unwrap().remove("data_block");
            wire["source_offsets"] = cadmpeg_core::json!([10, 15, 102]);
            let record: FeatureConstructionNamedTarget = json::from_value(wire).unwrap();
            record.validate_links(&index).unwrap();
            let mut rows: Vec<serde_json::Value> = namespace.arenas()["data_blocks"]
                .iter()
                .map(|row| json::to_value(row).unwrap())
                .collect();
            rows.push(cadmpeg_core::json!({"id":"nx:test:other-store#128","role":"column","block_ordinal":128,"source_offset":300,"byte_len":1}));
            namespace.set_arena(ctx, "data_blocks", &rows).unwrap();
            let index = super::NamedTargetIndex::new(&namespace).unwrap();
            let mut wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
            wire["source_offsets"] = cadmpeg_core::json!([10, 15, 103]);
            let record: FeatureConstructionNamedTarget = json::from_value(wire).unwrap();
            assert!(record.validate_links(&index).is_err());
        });
    }
}
