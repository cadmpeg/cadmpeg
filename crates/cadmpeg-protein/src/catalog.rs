// SPDX-License-Identifier: Apache-2.0
//! Decoding and aggregation of Protein `DefinitionIteratorProperties.bin`
//! catalog records (categories and descriptions).

use std::collections::HashMap;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;

use crate::framing::RecordFrame;
use crate::{take_lp_utf8, RECORD_MARKER};

/// Aggregated unambiguous categories and descriptions from one or more
/// `DefinitionIteratorProperties.bin` streams.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefinitionCatalog {
    categories: HashMap<(String, String), Option<Option<String>>>,
    descriptions: HashMap<(String, String), Option<Option<String>>>,
}

impl DefinitionCatalog {
    /// Decodes and merges every record frame into this catalog.
    pub fn extend_frames(&mut self, frames: &[RecordFrame]) -> Result<(), CodecError> {
        for frame in frames {
            let (entry, description) = decode_definition_entry(frame.bytes())?;
            let key = (entry.asset_id, entry.schema);
            let description =
                (!description.trim().is_empty()).then(|| description.trim().to_owned());
            insert_consistent(&mut self.categories, key.clone(), entry.category);
            insert_consistent(&mut self.descriptions, key, description);
        }
        Ok(())
    }

    /// Merges entries from `other`, collapsing any conflicting values to `None`.
    pub fn merge(&mut self, other: Self) {
        for (key, value) in other.categories {
            match value {
                Some(category) => insert_consistent(&mut self.categories, key, category),
                None => {
                    self.categories.insert(key, None);
                }
            }
        }
        for (key, value) in other.descriptions {
            match value {
                Some(description) => insert_consistent(&mut self.descriptions, key, description),
                None => {
                    self.descriptions.insert(key, None);
                }
            }
        }
    }

    /// Returns the unambiguous category stated for `(asset_id, schema)`.
    #[must_use]
    pub fn category(&self, asset_id: &str, schema: &str) -> Option<&str> {
        self.categories
            .get(&(asset_id.to_owned(), schema.to_owned()))
            .and_then(Option::as_ref)
            .and_then(Option::as_deref)
    }

    /// Returns the unambiguous trimmed non-empty description stated for
    /// `(asset_id, schema)`.
    #[must_use]
    pub fn description(&self, asset_id: &str, schema: &str) -> Option<&str> {
        self.descriptions
            .get(&(asset_id.to_owned(), schema.to_owned()))
            .and_then(Option::as_ref)
            .and_then(Option::as_deref)
    }

    /// Assigns unambiguous schema and category metadata to appearances whose
    /// `name` matches an entry's `asset_id`.
    pub fn apply_to_appearances(&self, appearances: &mut [Appearance]) {
        if self.categories.is_empty() {
            return;
        }
        let mut by_asset = HashMap::<&str, Vec<(&str, Option<&str>)>>::new();
        for ((asset_id, schema), category) in &self.categories {
            let category = category.as_ref().and_then(Option::as_deref);
            by_asset
                .entry(asset_id.as_str())
                .or_default()
                .push((schema.as_str(), category));
        }
        for appearance in appearances {
            let Some(name) = appearance.name.as_deref() else {
                continue;
            };
            let mut matches = by_asset
                .get(name)
                .into_iter()
                .flatten()
                .filter(|(schema, _)| {
                    appearance
                        .schema
                        .as_ref()
                        .is_none_or(|expected| expected == *schema)
                });
            if let Some(&(schema, category)) = matches.next() {
                if matches.next().is_none() {
                    appearance.schema = Some(schema.to_owned());
                    appearance.category = category.map(str::to_owned);
                }
            }
        }
    }
}

/// Decodes `DefinitionIteratorProperties.bin` record frames into a
/// [`DefinitionCatalog`].
pub fn decode_definition_catalog(frames: &[RecordFrame]) -> Result<DefinitionCatalog, CodecError> {
    let mut catalog = DefinitionCatalog::default();
    catalog.extend_frames(frames)?;
    Ok(catalog)
}

#[derive(Debug, PartialEq, Eq)]
struct DefinitionEntry {
    schema: String,
    asset_id: String,
    category: Option<String>,
}

fn malformed_definition_record() -> CodecError {
    CodecError::Malformed("Protein definition catalog record is malformed".into())
}

fn decode_definition_entry(record: &[u8]) -> Result<(DefinitionEntry, String), CodecError> {
    if !record.starts_with(RECORD_MARKER) {
        return Err(malformed_definition_record());
    }
    let mut position = RECORD_MARKER.len();
    let schema = take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    let flag = *record
        .get(position)
        .ok_or_else(malformed_definition_record)?;
    if flag > 1 {
        return Err(malformed_definition_record());
    }
    position += 1;
    let asset_id = take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    let version = View::u32_le_at(record, position).ok_or_else(malformed_definition_record)?;
    position += 4;
    if version > 3 {
        return Err(malformed_definition_record());
    }
    let category = if version >= 2 {
        Some(take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?)
    } else {
        None
    };
    if version >= 1 {
        take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    }
    if version == 3 {
        take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    }
    let description =
        take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    consume_catalog_strings(record, &mut position)?;
    consume_catalog_strings(record, &mut position)?;
    if record[position..].iter().any(|byte| *byte != 0) {
        return Err(malformed_definition_record());
    }
    Ok((
        DefinitionEntry {
            schema,
            asset_id,
            category,
        },
        description,
    ))
}

fn consume_catalog_strings(record: &[u8], position: &mut usize) -> Result<(), CodecError> {
    let count = View::u32_le_at(record, *position).ok_or_else(malformed_definition_record)?;
    *position += 4;
    let count = record
        .len()
        .checked_sub(*position)
        .and_then(|left| bounded_len(u64::from(count), 4, left))
        .ok_or_else(malformed_definition_record)?;
    for _ in 0..count {
        take_lp_utf8(record, position).ok_or_else(malformed_definition_record)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::bytes::push_lp;

    use super::{decode_definition_entry, DefinitionCatalog, DefinitionEntry};
    use crate::{
        framing, CONTINUATION_MARKER, PAGE_SIZE, RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER,
    };

    fn page_logical(logical: &[u8]) -> Vec<u8> {
        let mut bytes = u32::try_from(PAGE_SIZE)
            .expect("page size fits u32")
            .to_le_bytes()
            .to_vec();
        bytes.resize(STREAM_HEADER_LEN, 0);
        let first = logical.len().min(PAGE_SIZE - 4);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&logical[..first]);
        bytes.resize(STREAM_HEADER_LEN + PAGE_SIZE, 0);
        let mut rest = &logical[first..];
        while rest.len() > PAGE_SIZE - 8 {
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(CONTINUATION_MARKER);
            bytes.extend_from_slice(&rest[..PAGE_SIZE - 8]);
            rest = &rest[PAGE_SIZE - 8..];
        }
        if !rest.is_empty() {
            bytes.extend_from_slice(TERMINAL_MARKER);
            bytes.extend_from_slice(
                &u16::try_from(rest.len())
                    .expect("tail fits u16")
                    .to_le_bytes(),
            );
            bytes.extend_from_slice(&0_u16.to_le_bytes());
            bytes.extend_from_slice(rest);
            let end =
                STREAM_HEADER_LEN + (bytes.len() - STREAM_HEADER_LEN).next_multiple_of(PAGE_SIZE);
            bytes.resize(end, 0);
        }
        bytes
    }

    #[test]
    fn definition_catalog_uses_page_boundaries_when_payload_contains_a_start_marker() {
        let category: String = std::iter::repeat_n('x', 0x1_0080).collect();
        let mut logical = RECORD_MARKER.to_vec();
        push_lp(&mut logical, "GenericSchema");
        logical.push(0);
        push_lp(&mut logical, "Prism-001");
        push_lp(&mut logical, "Prism-001");
        logical.extend_from_slice(&2_u32.to_le_bytes());
        push_lp(&mut logical, &category);
        push_lp(&mut logical, "Default");
        push_lp(&mut logical, "Generated appearance");
        logical.extend_from_slice(&0_u32.to_le_bytes());
        logical.extend_from_slice(&1_u32.to_le_bytes());
        push_lp(&mut logical, "");

        let paged = page_logical(&logical);
        let frames = framing::record_frames(&paged).expect("frame catalog pages");
        let [frame] = frames.as_slice() else {
            panic!("marker-shaped length prefix must remain inside one logical record");
        };
        let (decoded, _) =
            decode_definition_entry(frame.bytes()).expect("decode framed definition record");
        assert_eq!(decoded.schema, "GenericSchema");
        assert_eq!(decoded.asset_id, "Prism-001");
        assert_eq!(decoded.category.as_deref(), Some(category.as_str()));
    }

    #[test]
    fn definition_catalog_uses_asset_and_schema_identity() {
        fn record(schema: &str, asset: &str, category: &str) -> Vec<u8> {
            let mut bytes = RECORD_MARKER.to_vec();
            push_lp(&mut bytes, schema);
            bytes.push(0);
            push_lp(&mut bytes, asset);
            push_lp(&mut bytes, asset);
            bytes.extend_from_slice(&2_u32.to_le_bytes());
            push_lp(&mut bytes, category);
            push_lp(&mut bytes, "Default");
            push_lp(&mut bytes, "");
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes
        }

        let mut catalog = DefinitionCatalog::default();
        for (schema, asset, category) in [
            ("PrismMetalSchema", "Prism-256", "Metal/Steel"),
            ("PrismMetalSchema", "Prism-256", "Metal/Steel"),
        ] {
            let bytes = record(schema, asset, category);
            let (entry, description) = decode_definition_entry(&bytes).expect("entry");
            assert_eq!(
                entry,
                DefinitionEntry {
                    schema: schema.to_owned(),
                    asset_id: asset.to_owned(),
                    category: Some(category.to_owned()),
                }
            );
            assert!(description.is_empty());
            cadmpeg_core::collections::insert_consistent(
                &mut catalog.categories,
                (entry.asset_id, entry.schema),
                entry.category,
            );
        }
        assert_eq!(catalog.categories.len(), 1);

        let conflict = record("PrismMetalSchema", "Prism-256", "Metal/Stainless");
        let (entry, _) = decode_definition_entry(&conflict).expect("entry");
        cadmpeg_core::collections::insert_consistent(
            &mut catalog.categories,
            (entry.asset_id, entry.schema),
            entry.category,
        );
        assert_eq!(catalog.category("Prism-256", "PrismMetalSchema"), None);

        let second_schema = record("GenericSchema", "Prism-256", "Metal/Steel");
        let (entry, _) = decode_definition_entry(&second_schema).expect("entry");
        cadmpeg_core::collections::insert_consistent(
            &mut catalog.categories,
            (entry.asset_id, entry.schema),
            entry.category,
        );
        assert_eq!(catalog.categories.len(), 2);
        assert_eq!(
            catalog.category("Prism-256", "GenericSchema"),
            Some("Metal/Steel")
        );
    }
}
