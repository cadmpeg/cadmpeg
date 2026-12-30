// SPDX-License-Identifier: Apache-2.0
//! Feature labels: the name, the class, and the participants of a feature,
//! and the linked header that joins a label to its owner.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{unique_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::pmdc::{reference_list, type_id_string, PmDcReferenceList};
use crate::reader::Cursor;
use crate::record_identity::{Located, RecordPayload};

pub(crate) const FEATURE_LABEL_TYPE: [u8; 16] = [
    0x2b, 0xa4, 0x48, 0x2b, 0xd2, 0x11, 0x58, 0x64, 0x60, 0x00, 0x74, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcLinkedHeader {
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) values: [u32; 2],
    /// The u32 that segment major versions from 28 store after `values`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linked_flags_extension"
    )]
    pub(crate) flags_extension: Option<u32>,
    pub(crate) owner: crate::pmdc::PmDcReference,
    pub(crate) parent: crate::pmdc::PmDcReference,
    pub(crate) next: crate::pmdc::PmDcReference,
}

cadmpeg_core::named_optional_field!(deserialize_linked_flags_extension, u32, "flags_extension");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct ClassId(pub(crate) NativeBytes<[u8; 16]>);

impl std::fmt::Display for ClassId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Serialize for ClassId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl TryFrom<String> for ClassId {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("class_id must contain 32 lowercase hexadecimal digits".into());
        }
        let mut bytes = [0; 16];
        for (byte, digits) in bytes.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
            let digit = |digit: u8| match digit {
                b'0'..=b'9' => digit.checked_sub(b'0'),
                b'a'..=b'f' => digit.checked_sub(b'a').and_then(|v| v.checked_add(10)),
                _ => None,
            };
            let hi = digit(digits[0]).ok_or_else(|| {
                "class_id must contain 32 lowercase hexadecimal digits".to_owned()
            })?;
            let lo = digit(digits[1]).ok_or_else(|| {
                "class_id must contain 32 lowercase hexadecimal digits".to_owned()
            })?;
            *byte = (hi << 4) | lo;
        }
        Ok(Self(bytes.into()))
    }
}

impl From<ClassId> for String {
    fn from(value: ClassId) -> Self {
        type_id_string(value.0.into_inner())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmDcFeatureLabelPayloadWire")]
pub(crate) struct PmDcFeatureLabelPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcLinkedHeader,
    pub(crate) index: u32,
    pub(crate) participants: PmDcReferenceList,
    pub(crate) name: String,
    /// The stored code units, present only when they hold an unpaired
    /// surrogate that `name` replaces with U+FFFD.
    pub(crate) name_units: Option<Vec<u16>>,
    pub(crate) class_id: ClassId,
}

#[derive(Serialize)]
struct PmDcFeatureLabelPayloadRef<'a> {
    save_version_major: u8,
    header: &'a PmDcLinkedHeader,
    index: u32,
    participants: &'a PmDcReferenceList,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name_units: Option<&'a [u16]>,
    class_id: &'a ClassId,
}

impl Serialize for PmDcFeatureLabelPayload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PmDcFeatureLabelPayloadRef {
            save_version_major: self.save_version_major,
            header: &self.header,
            index: self.index,
            participants: &self.participants,
            name: self.name.as_str(),
            name_units: self.name_units.as_deref(),
            class_id: &self.class_id,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PmDcFeatureLabelPayloadWire {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcLinkedHeader,
    pub(crate) index: u32,
    pub(crate) participants: PmDcReferenceList,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name_units"
    )]
    pub(crate) name_units: Option<Vec<u16>>,
    pub(crate) class_id: String,
}

cadmpeg_core::named_optional_field!(deserialize_name_units, Vec<u16>, "name_units");

impl TryFrom<PmDcFeatureLabelPayloadWire> for PmDcFeatureLabelPayload {
    type Error = String;
    fn try_from(wire: PmDcFeatureLabelPayloadWire) -> Result<Self, Self::Error> {
        // Exact code units accompany a name only when they are not valid
        // UTF-16 and the name is their replacement decoding.
        if let Some(units) = &wire.name_units {
            if String::from_utf16(units).is_ok() || String::from_utf16_lossy(units) != wire.name {
                return Err(
                    "Inventor feature label code units are valid UTF-16 or differ from its name"
                        .into(),
                );
            }
        }
        Ok(Self {
            save_version_major: wire.save_version_major,
            header: wire.header,
            index: wire.index,
            participants: wire.participants,
            name: wire.name,
            name_units: wire.name_units,
            class_id: ClassId::try_from(wire.class_id)?,
        })
    }
}

impl From<PmDcFeatureLabelPayload> for PmDcFeatureLabelPayloadWire {
    fn from(value: PmDcFeatureLabelPayload) -> Self {
        Self {
            save_version_major: value.save_version_major,
            header: value.header,
            index: value.index,
            participants: value.participants,
            name: value.name.as_str().to_owned(),
            name_units: value.name_units,
            class_id: value.class_id.into(),
        }
    }
}

impl PmDcFeatureLabelPayload {
    pub(crate) fn name(&self) -> Option<&str> {
        (!self.name.trim().is_empty()).then_some(self.name.as_str())
    }

    pub(crate) fn class_id(&self) -> ClassId {
        self.class_id
    }

    pub(crate) fn name_replaced(&self) -> bool {
        self.name_units.is_some()
    }
}

pub(crate) fn linked_header(
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<PmDcLinkedHeader, CodecError> {
    Ok(PmDcLinkedHeader {
        header_value: cursor.u32("linked header value")?,
        header_id: cursor.u16("linked header id")?,
        values: [
            cursor.u32("linked header value 0")?,
            cursor.u32("linked header value 1")?,
        ],
        flags_extension: crate::pmdc::flags_extension(cursor, version)?,
        owner: cursor.reference("linked header owner reference")?,
        parent: cursor.reference("linked header parent reference")?,
        next: cursor.reference("linked header next reference")?,
    })
}

pub(crate) fn parse_label(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeatureLabelPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = linked_header(&mut cursor, version)?;
    let index = cursor.u32("feature label index")?;
    let participants = reference_list(&mut cursor, 2, "feature-label participants")?;
    let (name, name_units) = cursor.utf16_units(ctx, "feature label")?;
    let class_id_bytes = cursor.array("feature-label class id")?;
    let class_id = type_id_string(class_id_bytes);
    cursor.finish("feature label")?;
    PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
        save_version_major: version,
        header,
        index,
        participants,
        name,
        name_units,
        class_id,
    })
    .map_err(CodecError::malformed)
}

pub(crate) type PmDcFeatureLabel = Located<PmDcFeatureLabelPayload>;

/// The labels by segment token and ordinal of the record that owns them; `None`
/// where a record owns two.
pub(crate) fn labels_by_owner(
    labels: &[PmDcFeatureLabel],
) -> HashMap<(&str, u32), Option<&PmDcFeatureLabel>> {
    unique_index(labels.iter().filter_map(|label| {
        let owner = label.header.owner.record_ordinal()?;
        Some(((label.identity.segment_token.as_str(), owner), label))
    }))
}

impl RecordPayload for PmDcFeatureLabelPayload {
    const KIND: &'static str = "feature-label";
}
