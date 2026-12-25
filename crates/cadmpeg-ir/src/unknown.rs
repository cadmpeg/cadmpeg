// SPDX-License-Identifier: Apache-2.0
//! Retained source records without a typed IR interpretation.

use std::collections::BTreeSet;
use std::sync::Arc;

use cadmpeg_core::decode::ArenaClass;

use crate::ids::{Identity, UnknownId};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A format-specific product record.
///
/// `CadIr::native_unknowns_iter` reads this type from the reserved `unknowns`
/// arena through `arena_iter_as`, whose bound is `T: DeserializeOwned`.
///
/// The product projection contains only identity and links. Extra source
/// fields require an explicit raw [`UnknownRecord`] read; this reader must not
/// silently discard them.
///
/// Product links carry admitted identities, including identities whose targets
/// will be added later during document assembly.
///
/// ```compile_fail
/// let mut record = cadmpeg_ir::NativeUnknownRecord {
///     id: "test:source:unknown#0".try_into().unwrap(),
///     links: Vec::new(),
/// };
/// record.links.push(String::from("malformed"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NativeUnknownRecord {
    /// Arena id.
    pub id: UnknownId,
    /// Related entity IDs from any document arena.
    pub links: Vec<Identity>,
}

/// Raw source retention facts. Digest text and extents are producer evidence;
/// authoritative sidecar admission checks them before recovery or replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RawRetainedBytes {
    /// The source bytes themselves.
    Inline {
        /// Retained source bytes.
        #[serde(with = "crate::source_fidelity::arc_bytes")]
        #[cfg_attr(feature = "schema", schemars(with = "String"))]
        data: Arc<[u8]>,
    },
    /// Unavailable source bytes, described by their length and digest.
    Digest {
        /// Number of source bytes.
        byte_len: u64,
        /// Lowercase hexadecimal SHA-256 of the source bytes.
        sha256: String,
    },
}

impl TryFrom<&UnknownRecord> for NativeUnknownRecord {
    type Error = crate::native::NativeConvertError;

    fn try_from(record: &UnknownRecord) -> Result<Self, Self::Error> {
        let links = record
            .links()
            .iter()
            .enumerate()
            .map(|(index, link)| {
                Identity::new(link.clone()).map_err(|error| {
                    Self::Error::InvalidCollection(format!(
                        "native unknown {} link {index}: {error}",
                        record.id()
                    ))
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            id: record.id().clone(),
            links,
        })
    }
}

impl From<&NativeUnknownRecord> for crate::native::NativeRecord {
    /// The projection states one field, a list of identity strings, so the
    /// record it builds cannot nest and this conversion cannot fail.
    fn from(record: &NativeUnknownRecord) -> Self {
        let links = (
            "links".to_owned(),
            crate::native::NativeField::TextList(
                record
                    .links
                    .iter()
                    .map(|link| link.as_str().to_owned())
                    .collect(),
            ),
        );
        Self::from_identity(record.id.clone(), Some(links))
    }
}

/// A recognized source record represented by location, retained image, and
/// links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UnknownRecord {
    /// Arena id.
    id: UnknownId,
    /// Byte offset of the record within its source stream.
    offset: u64,
    /// Retained image of the record bytes: the bytes themselves, or the
    /// length and digest of bytes that are not retained. One or the other,
    /// never both, so no record can state an extent or a digest that
    /// contradicts the bytes beside it.
    retention: RawRetainedBytes,
    /// Related entity IDs from any document arena.
    links: Vec<String>,
    /// The classes its bytes can hold undecoded, which the sidecar record of
    /// it states. The record itself does not store them.
    #[serde(skip)]
    untyped: BTreeSet<ArenaClass>,
}

impl UnknownRecord {
    /// Retains source bytes and derives their length and SHA-256 digest.
    #[must_use]
    pub fn retained(id: UnknownId, offset: u64, data: Vec<u8>, links: Vec<String>) -> Self {
        Self::retained_arc(id, offset, data.into(), links)
    }

    /// Retains shared source bytes and derives their length and SHA-256 digest.
    #[must_use]
    pub fn retained_arc(id: UnknownId, offset: u64, data: Arc<[u8]>, links: Vec<String>) -> Self {
        Self {
            id,
            offset,
            retention: RawRetainedBytes::Inline { data },
            links,
            untyped: BTreeSet::new(),
        }
    }

    /// Records unavailable source bytes by their producer-supplied length and digest.
    #[must_use]
    pub fn unavailable(
        id: UnknownId,
        offset: u64,
        byte_len: u64,
        sha256: impl Into<String>,
        links: Vec<String>,
    ) -> Self {
        Self {
            id,
            offset,
            retention: RawRetainedBytes::Digest {
                byte_len,
                sha256: sha256.into(),
            },
            links,
            untyped: BTreeSet::new(),
        }
    }

    /// Marks the record as kept without decoding, with the content classes its
    /// bytes can hold (§3.1, Unrepresented). The classes join any already
    /// marked.
    #[must_use]
    pub fn with_untyped(mut self, classes: impl IntoIterator<Item = ArenaClass>) -> Self {
        self.untyped.extend(classes);
        self
    }

    /// Returns the content classes the record's bytes can hold undecoded.
    #[must_use]
    pub const fn untyped(&self) -> &BTreeSet<ArenaClass> {
        &self.untyped
    }

    pub(crate) fn into_parts(self) -> (UnknownId, u64, RawRetainedBytes, BTreeSet<ArenaClass>) {
        (self.id, self.offset, self.retention, self.untyped)
    }

    /// Returns the arena id.
    #[must_use]
    pub fn id(&self) -> &UnknownId {
        &self.id
    }

    /// Replaces the arena id during namespace composition.
    pub fn set_id(&mut self, id: UnknownId) {
        self.id = id;
    }

    /// Returns the byte offset within the source stream.
    #[must_use]
    pub const fn offset(&self) -> u64 {
        self.offset
    }

    /// Returns the retained bytes when available.
    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        match &self.retention {
            RawRetainedBytes::Inline { data } => Some(data),
            RawRetainedBytes::Digest { .. } => None,
        }
    }

    /// Retains source bytes. Their length and digest become functions of them.
    pub fn retain_data(&mut self, data: Vec<u8>) {
        self.retention = RawRetainedBytes::Inline { data: data.into() };
    }

    /// Returns the related entity IDs.
    #[must_use]
    pub fn links(&self) -> &[String] {
        &self.links
    }

    /// Borrow immutable identity text and mutable outgoing links as disjoint fields.
    pub(crate) fn id_and_links_mut(&mut self) -> (&str, &mut Vec<String>) {
        (self.id.as_str(), &mut self.links)
    }

    /// Returns the related entity IDs for reference resolution.
    #[must_use]
    pub fn links_mut(&mut self) -> &mut Vec<String> {
        &mut self.links
    }
}

#[cfg(test)]
mod tests {
    use super::{NativeUnknownRecord, UnknownRecord};
    use crate::ids::UnknownId;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn product_projection_checks_raw_link_identity_without_changing_evidence() {
        for link in [
            "",
            "missing",
            "test:body#0",
            "test:model:body#",
            "test:model:body#with space",
        ] {
            let raw = UnknownRecord::retained(
                UnknownId::mint("test:source:unknown#0").unwrap(),
                0,
                vec![1],
                vec![link.to_owned()],
            );
            let error = NativeUnknownRecord::try_from(&raw).unwrap_err();
            assert!(error.to_string().contains(raw.id().as_str()), "{error}");
            assert!(error.to_string().contains("link 0"), "{error}");
            let wire = json::to_value(&raw).unwrap();
            assert_eq!(json::from_value::<UnknownRecord>(wire).unwrap(), raw);
        }
        let raw = UnknownRecord::retained(
            UnknownId::mint("test:source:unknown#0").unwrap(),
            0,
            vec![1],
            vec!["test:model:body#unresolved".into()],
        );
        let product = NativeUnknownRecord::try_from(&raw).unwrap();
        assert_eq!(product.links[0].as_str(), "test:model:body#unresolved");
    }

    #[test]
    fn raw_source_facts_survive_document_admission_without_becoming_a_product_projection() {
        let record = UnknownRecord::unavailable(
            UnknownId::mint("synthetic:source:unknown#0").unwrap(),
            u64::MAX,
            1,
            "wire-value",
            vec![],
        );
        let wire = json::to_value(&record).unwrap();
        assert_eq!(json::from_value::<UnknownRecord>(wire).unwrap(), record);
        let mut ir = crate::CadIr::empty();
        ir.native
            .namespace_any_mut(crate::codec_id!("synthetic"))
            .set_arena(
                &crate::native::test_ctx(),
                "unknowns",
                std::slice::from_ref(&record),
            )
            .unwrap();
        let parsed = crate::CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
        assert_eq!(parsed, ir);
        let raw = parsed
            .native
            .namespace_any("synthetic")
            .unwrap()
            .arena_as::<UnknownRecord>("unknowns")
            .unwrap();
        assert_eq!(raw, std::slice::from_ref(&record));
        let error = parsed.native_unknowns("synthetic").unwrap_err();
        assert_eq!(
            error.to_string(),
            "native arena unknowns: native record synthetic:source:unknown#0: unknown field `offset`, expected `id` or `links`"
        );

        let mut inline = record;
        inline.retain_data(vec![1]);
        assert_eq!(inline.offset(), u64::MAX);
        assert_eq!(inline.data(), Some([1].as_slice()));
        let wire = json::to_value(&inline).unwrap();
        assert_eq!(json::from_value::<UnknownRecord>(wire).unwrap(), inline);
    }

    #[test]
    fn product_unknown_projection_refuses_extra_fields_and_absent_links() {
        let mut wire = cadmpeg_core::json!({"id": "synthetic:source:unknown#0", "links": []});
        let record = json::from_value::<NativeUnknownRecord>(wire.clone()).unwrap();
        assert!(record.links.is_empty());
        let error = json::from_value::<NativeUnknownRecord>(
            cadmpeg_core::json!({"id": "synthetic:source:unknown#0"}),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("missing field `links`"),
            "{error}"
        );
        wire["zz_bogus"] = true.into();
        let error = json::from_value::<NativeUnknownRecord>(wire).unwrap_err();
        assert_eq!(
            error.to_string(),
            "unknown field `zz_bogus`, expected `id` or `links`"
        );
    }

    #[test]
    fn retained_record_preserves_source_bytes() {
        let record = UnknownRecord::retained(
            UnknownId::mint("synthetic:model:unknown#0").expect("valid identity"),
            7,
            vec![1, 2, 3],
            vec!["synthetic:model:point#0".into()],
        );

        assert_eq!(record.data(), Some([1, 2, 3].as_slice()));
    }

    #[test]
    fn an_unretained_record_states_its_extent_and_digest() {
        let wire = cadmpeg_core::json!({
            "id": "synthetic:model:unknown#0",
            "offset": 7,
            "retention": {
                "kind": "digest", "byte_len": 99,
                "sha256": "wire-value"
            },
            "links": ["synthetic:model:point#0"]
        });

        let record: UnknownRecord =
            json::from_value(wire.clone()).expect("deserialize unknown-record wire");

        assert!(
            matches!(&record.retention, super::RawRetainedBytes::Digest { byte_len: 99, sha256 } if sha256 == "wire-value")
        );
        assert_eq!(record.data(), None);
        assert_eq!(
            json::to_value(record).expect("serialize unknown-record wire"),
            wire
        );
    }

    /// An extent or a digest beside the retained bytes has no place on the
    /// wire, and an unknown key is refused rather than dropped.
    #[test]
    fn a_retained_record_cannot_restate_its_extent_or_digest() {
        let wire = cadmpeg_core::json!({
            "id": "synthetic:model:unknown#0",
            "offset": 7,
            "retention": {"kind": "inline", "data": "AQID"},
            "links": []
        });
        let record: UnknownRecord =
            json::from_value(wire.clone()).expect("deserialize unknown-record wire");
        assert_eq!(
            json::to_value(record).expect("serialize unknown-record wire"),
            wire
        );

        for (key, value) in [
            ("byte_len", cadmpeg_core::json!(99)),
            ("sha256", cadmpeg_core::json!("not-the-digest-of-the-bytes")),
        ] {
            let mut restated = wire.clone();
            restated["retention"][key] = value;
            let error = json::from_value::<UnknownRecord>(restated)
                .expect_err("the retained bytes own their extent and digest")
                .to_string();
            assert_eq!(
                error,
                format!("unknown field `{key}`, expected `data`"),
                "{key}"
            );
        }

        let mut bogus = wire;
        bogus["zz_bogus"] = cadmpeg_core::json!(true);
        let error = json::from_value::<UnknownRecord>(bogus)
            .expect_err("an unknown key is refused")
            .to_string();
        assert_eq!(
            error,
            "unknown field `zz_bogus`, expected one of `id`, `offset`, `retention`, `links`"
        );
    }
}

mod identity_rewrite;
pub mod part;
