// SPDX-License-Identifier: Apache-2.0
//! Record identities and located payloads with flat wire fields.

use std::collections::HashMap;

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::IdentityKey;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::pmdc::type_id_string;
use crate::records::RseRecordFrame;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct RecordTypeId(String);

impl RecordTypeId {
    pub(crate) fn from_bytes(value: [u8; 16]) -> Self {
        Self(type_id_string(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RecordTypeId {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 32
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            Ok(Self(value))
        } else {
            Err("type_id must contain 32 lowercase hexadecimal digits")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordIdentity {
    pub(crate) segment_token: IdentityKey,
    pub(crate) record_ordinal: u32,
    pub(crate) type_id: RecordTypeId,
}

pub(crate) fn write_record_id(
    out: &mut impl std::fmt::Write,
    kind: &str,
    segment_token: &impl std::fmt::Display,
    record_ordinal: u32,
) -> std::fmt::Result {
    write!(out, "inventor:pmdc:{kind}#{segment_token}-{record_ordinal}")
}

pub(crate) fn record_id(
    kind: &str,
    segment_token: impl std::fmt::Display,
    record_ordinal: u32,
) -> String {
    let mut text = String::new();
    // Writing into a String does not fail. The format string stays in `write_record_id`.
    write_record_id(&mut text, kind, &segment_token, record_ordinal).unwrap_or(());
    text
}

impl RecordIdentity {
    pub(crate) fn id(&self, kind: &str) -> String {
        record_id(kind, &self.segment_token, self.record_ordinal)
    }

    pub(crate) fn admit(
        ctx: &DecodeContext<'_>,
        type_id: [u8; 16],
        segment_token: &IdentityKey,
        record_ordinal: u32,
        operation: &'static str,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, operation)?;
        Ok(Self {
            segment_token: segment_token.clone(),
            record_ordinal,
            type_id: RecordTypeId::from_bytes(type_id),
        })
    }

    pub(crate) fn key(&self) -> Result<IdentityKey, CodecError> {
        let key = format!("{}-{}", self.segment_token, self.record_ordinal);
        IdentityKey::try_new(key).map_err(CodecError::malformed)
    }
}

pub(crate) trait RecordPayload {
    const KIND: &'static str;
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Located<T> {
    pub(crate) identity: RecordIdentity,
    payload: T,
}

impl<T> Located<T> {
    pub(crate) fn with_identity(value: T, identity: RecordIdentity) -> Self {
        Self {
            identity,
            payload: value,
        }
    }

    pub(crate) fn new(
        value: T,
        type_id: RecordTypeId,
        segment_token: IdentityKey,
        record_ordinal: u32,
    ) -> Self {
        Self::with_identity(
            value,
            RecordIdentity {
                segment_token,
                record_ordinal,
                type_id,
            },
        )
    }

    pub(crate) fn edit(&mut self, change: impl FnOnce(&mut T)) {
        change(&mut self.payload);
    }
}

/// The records by segment token and ordinal; `None` where two records share
/// an address.
pub(crate) fn record_index<T>(records: &[Located<T>]) -> HashMap<(&str, u32), Option<&Located<T>>> {
    unique_index(records.iter().map(|record| {
        let identity = &record.identity;
        (
            (identity.segment_token.as_str(), identity.record_ordinal),
            record,
        )
    }))
}

/// The records by identity; `None` where two records share one.
pub(crate) fn records_by_id<T: RecordPayload>(
    records: &[Located<T>],
) -> HashMap<String, Option<&Located<T>>> {
    unique_index(records.iter().map(|record| (record.id(), record)))
}

pub(crate) fn push_record<T>(
    ctx: &DecodeContext<'_>,
    records: &mut Vec<Located<T>>,
    value: T,
    segment_token: &IdentityKey,
    record: &RseRecordFrame<'_>,
    operation: &'static str,
) -> Result<(), CodecError> {
    let identity = RecordIdentity::admit(
        ctx,
        record.type_id,
        segment_token,
        record.ordinal,
        operation,
    )?;
    records.push(Located::with_identity(value, identity));
    Ok(())
}

pub(crate) fn push_parsed<T>(
    ctx: &DecodeContext<'_>,
    records: &mut Vec<Located<T>>,
    parsed: Result<T, CodecError>,
    segment_token: &IdentityKey,
    record: &RseRecordFrame<'_>,
    operation: &'static str,
) -> Result<(), CodecError> {
    push_record(ctx, records, parsed?, segment_token, record, operation)
}

pub(crate) fn push_identity(
    ctx: &DecodeContext<'_>,
    records: &mut Vec<RecordIdentity>,
    segment_token: &IdentityKey,
    record: &RseRecordFrame<'_>,
    operation: &'static str,
) -> Result<(), CodecError> {
    records.push(RecordIdentity::admit(
        ctx,
        record.type_id,
        segment_token,
        record.ordinal,
        operation,
    )?);
    Ok(())
}

impl<T: RecordPayload> Located<T> {
    pub(crate) fn id(&self) -> String {
        self.identity.id(T::KIND)
    }
}

impl<T> std::ops::Deref for Located<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.payload
    }
}

#[derive(Deserialize)]
struct LocatedWire<T> {
    id: String,
    type_id: RecordTypeId,
    segment_token: String,
    record_ordinal: u32,
    #[serde(flatten)]
    value: T,
}

struct LocatedId<'a, T: RecordPayload> {
    identity: &'a RecordIdentity,
    payload: std::marker::PhantomData<T>,
}

impl<T: RecordPayload> std::fmt::Display for LocatedId<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_record_id(
            formatter,
            T::KIND,
            &self.identity.segment_token,
            self.identity.record_ordinal,
        )
    }
}

impl<T: RecordPayload> Serialize for LocatedId<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[derive(Serialize)]
#[serde(bound(serialize = "T: Serialize"))]
struct LocatedWireView<'a, T: RecordPayload> {
    id: LocatedId<'a, T>,
    type_id: &'a str,
    segment_token: &'a str,
    record_ordinal: u32,
    #[serde(flatten)]
    value: &'a T,
}

impl<T: RecordPayload + Serialize> Serialize for Located<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LocatedWireView {
            id: LocatedId {
                identity: &self.identity,
                payload: std::marker::PhantomData,
            },
            type_id: self.identity.type_id.as_str(),
            segment_token: self.identity.segment_token.as_str(),
            record_ordinal: self.identity.record_ordinal,
            value: &self.payload,
        }
        .serialize(serializer)
    }
}

impl<'de, T: RecordPayload + Deserialize<'de>> Deserialize<'de> for Located<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = LocatedWire::<T>::deserialize(deserializer)?;
        let segment_token = IdentityKey::try_new(wire.segment_token)
            .map_err(|error| serde::de::Error::custom(format!("segment_token: {error}")))?;
        let value = Self::new(wire.value, wire.type_id, segment_token, wire.record_ordinal);
        if wire.id != value.id() {
            return Err(serde::de::Error::custom(
                "id disagrees with segment_token or record_ordinal",
            ));
        }
        Ok(value)
    }
}

pub(crate) fn history_feature_id(identity: &RecordIdentity) -> Result<FeatureId, CodecError> {
    Ok(FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        identity.key()?,
    ))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    #[test]
    fn located_records_reject_invalid_type_guids() {
        #[derive(serde::Deserialize)]
        struct Payload {}
        impl super::RecordPayload for Payload {
            const KIND: &'static str = "test";
        }
        for type_id in [
            "not-a-guid",
            "",
            "0000000000000000000000000000000",
            "ABCDEF0123456789abcdef0123456789ab",
        ] {
            assert!(super::RecordTypeId::try_from(type_id.to_owned()).is_err());
            let wire = cadmpeg_core::json!({"id": "inventor:pmdc:test#segment-0", "type_id": type_id, "segment_token": "segment", "record_ordinal": 0});
            assert!(json::from_value::<super::Located<Payload>>(wire).is_err());
        }
    }

    #[test]
    fn parsed_record_refuses_entity_limit_before_collection_push() {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (limited, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("limited context");
        let token = cadmpeg_ir::ids::IdentityKey::encode_segment("segment");
        let record = crate::records::RseRecordFrame::empty([0; 16], 1);
        let mut records = Vec::new();
        assert!(matches!(
            super::push_record(
                &limited,
                &mut records,
                7_u32,
                &token,
                &record,
                "admit parsed record",
            ),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit parsed record"
        ));
        assert!(records.is_empty());

        let (service, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        super::push_record(
            &service,
            &mut records,
            7_u32,
            &token,
            &record,
            "admit parsed record",
        )
        .expect("append the parsed record");
        assert_eq!(records.len(), 1);
    }

    #[test]
    fn a_record_id_names_its_kind_segment_and_ordinal() {
        let token = cadmpeg_ir::ids::IdentityKey::try_new("segment").expect("token");
        let identity = super::RecordIdentity {
            segment_token: token,
            record_ordinal: 4,
            type_id: super::RecordTypeId::from_bytes([0x11; 16]),
        };
        assert_eq!(
            identity.id("sketch-entity"),
            "inventor:pmdc:sketch-entity#segment-4"
        );
        assert_eq!(
            super::record_id("parameter", "seg", 2),
            "inventor:pmdc:parameter#seg-2"
        );
    }
}
