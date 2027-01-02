// SPDX-License-Identifier: Apache-2.0
//! Decoding and aggregation of Protein `DefinitionIteratorProperties.bin`
//! catalog records (categories and descriptions).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::HashMap;

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;

use crate::framing::RecordFrame;
use crate::{take_lp_utf8, RECORD_MARKER};

#[derive(Clone, Debug, PartialEq, Eq)]
enum CatalogValue {
    Unstated,
    Stated(String),
    Conflict,
}

impl CatalogValue {
    fn from_option(value: Option<String>) -> Self {
        value.map_or(Self::Unstated, Self::Stated)
    }

    fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Stated(text) => Some(text.as_str()),
            Self::Unstated | Self::Conflict => None,
        }
    }
}

type CatalogMap = HashMap<(String, String), CatalogValue>;

fn insert_tracked(
    target: &mut CatalogMap,
    key: (String, String),
    value: CatalogValue,
    field: &str,
    conflicts: &mut Vec<String>,
) {
    let Some(held) = target.get_mut(&key) else {
        target.insert(key, value);
        return;
    };
    match (held, value) {
        (slot @ CatalogValue::Unstated, next) => *slot = next,
        (CatalogValue::Stated(_), CatalogValue::Unstated) | (CatalogValue::Conflict, _) => {}
        (CatalogValue::Stated(prev), CatalogValue::Stated(next)) if *prev == next => {}
        (slot @ CatalogValue::Stated(_), CatalogValue::Stated(_)) => {
            *slot = CatalogValue::Conflict;
            conflicts.push(format!(
                "Protein definition catalog entries for ({}, {}) have conflicting {field} values",
                key.0, key.1
            ));
        }
        (slot @ CatalogValue::Stated(_), CatalogValue::Conflict) => {
            *slot = CatalogValue::Conflict;
        }
    }
}

fn merge_map(
    target: &mut CatalogMap,
    source: CatalogMap,
    field: &str,
    conflicts: &mut Vec<String>,
) {
    for (key, value) in source {
        insert_tracked(target, key, value, field, conflicts);
    }
}

fn lookup<'a>(map: &'a CatalogMap, asset_id: &str, schema: &str) -> Option<&'a str> {
    map.get(&(asset_id.to_owned(), schema.to_owned()))
        .and_then(CatalogValue::as_deref)
}

fn non_empty_trimmed(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Aggregated unambiguous categories and descriptions from one or more
/// `DefinitionIteratorProperties.bin` streams.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefinitionCatalog {
    categories: CatalogMap,
    descriptions: CatalogMap,
    /// Conflicts observed while aggregating category or description entries.
    pub conflicts: Vec<String>,
}

impl DefinitionCatalog {
    /// Merges entries from `other`, collapsing any conflicting values to `None`.
    pub fn merge(&mut self, other: Self) {
        self.conflicts.extend(other.conflicts);
        merge_map(
            &mut self.categories,
            other.categories,
            "category",
            &mut self.conflicts,
        );
        merge_map(
            &mut self.descriptions,
            other.descriptions,
            "description",
            &mut self.conflicts,
        );
    }

    /// Returns the unambiguous category stated for `(asset_id, schema)`.
    #[must_use]
    pub fn category(&self, asset_id: &str, schema: &str) -> Option<&str> {
        lookup(&self.categories, asset_id, schema)
    }

    /// Returns the unambiguous trimmed non-empty description stated for
    /// `(asset_id, schema)`.
    #[must_use]
    pub fn description(&self, asset_id: &str, schema: &str) -> Option<&str> {
        lookup(&self.descriptions, asset_id, schema)
    }

    /// Assigns unambiguous schema and category metadata to appearances whose
    /// `name` matches an entry's `asset_id`.
    pub fn apply_to_appearances(&self, appearances: &mut [Appearance]) {
        if self.categories.is_empty() {
            return;
        }
        let mut by_asset = HashMap::<&str, Vec<(&str, Option<&str>)>>::new();
        for ((asset_id, schema), category) in &self.categories {
            by_asset
                .entry(asset_id.as_str())
                .or_default()
                .push((schema.as_str(), category.as_deref()));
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
    for frame in frames {
        let (entry, description) = decode_definition_entry(frame.bytes())?;
        let key = (entry.asset_id, entry.schema);
        insert_tracked(
            &mut catalog.categories,
            key.clone(),
            CatalogValue::from_option(entry.category),
            "category",
            &mut catalog.conflicts,
        );
        insert_tracked(
            &mut catalog.descriptions,
            key,
            CatalogValue::from_option(non_empty_trimmed(&description)),
            "description",
            &mut catalog.conflicts,
        );
    }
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
    position = position
        .checked_add(1)
        .ok_or_else(malformed_definition_record)?;
    let asset_id = take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?;
    let version = View::u32_le_at(record, position).ok_or_else(malformed_definition_record)?;
    position = position
        .checked_add(4)
        .ok_or_else(malformed_definition_record)?;
    if version > 3 {
        return Err(malformed_definition_record());
    }
    let category = if version >= 2 {
        non_empty_trimmed(
            &take_lp_utf8(record, &mut position).ok_or_else(malformed_definition_record)?,
        )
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
    let tail = record
        .get(position..)
        .ok_or_else(malformed_definition_record)?;
    if tail.iter().any(|byte| *byte != 0) {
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
    *position = position
        .checked_add(4)
        .ok_or_else(malformed_definition_record)?;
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

    use super::{decode_definition_catalog, decode_definition_entry, DefinitionEntry};
    use crate::framing::{self, page_logical};
    use crate::RECORD_MARKER;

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

        let paged = page_logical(&logical).expect("page catalog record");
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
        fn catalog_of(schema: &str, asset: &str, category: &str) -> super::DefinitionCatalog {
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
            let (entry, description) = decode_definition_entry(&bytes).expect("entry");
            assert_eq!(
                entry,
                DefinitionEntry {
                    schema: schema.to_owned(),
                    asset_id: asset.to_owned(),
                    category: super::non_empty_trimmed(category),
                }
            );
            assert!(description.is_empty());
            let paged = page_logical(&bytes).expect("page record");
            let frames = framing::record_frames(&paged).expect("frame record");
            decode_definition_catalog(&frames).expect("decode catalog")
        }

        let mut catalog = catalog_of("PrismMetalSchema", "Prism-256", "Metal/Steel");
        catalog.merge(catalog_of("PrismMetalSchema", "Prism-256", "Metal/Steel"));
        assert_eq!(catalog.categories.len(), 1);
        assert_eq!(
            catalog.category("Prism-256", "PrismMetalSchema"),
            Some("Metal/Steel")
        );

        catalog.merge(catalog_of(
            "PrismMetalSchema",
            "Prism-256",
            "Metal/Stainless",
        ));
        assert_eq!(catalog.category("Prism-256", "PrismMetalSchema"), None);
        assert_eq!(catalog.conflicts.len(), 1);
        assert!(catalog.conflicts[0].contains("category"));

        catalog.merge(catalog_of("GenericSchema", "Prism-256", "Metal/Steel"));
        assert_eq!(catalog.categories.len(), 2);
        assert_eq!(
            catalog.category("Prism-256", "GenericSchema"),
            Some("Metal/Steel")
        );

        catalog.merge(catalog_of("GenericSchema", "EmptyCat", "   "));
        assert_eq!(catalog.category("EmptyCat", "GenericSchema"), None);

        // A missing value does not erase a stated value, and a later stated value
        // fills an unstated slot without un-poisoning a conflict.
        let mut keep = catalog_of("GenericSchema", "KeepCat", "Wood/Oak");
        keep.merge(catalog_of("GenericSchema", "KeepCat", "   "));
        assert_eq!(keep.category("KeepCat", "GenericSchema"), Some("Wood/Oak"));
        assert!(keep.conflicts.is_empty());

        let mut fill = catalog_of("GenericSchema", "FillCat", "   ");
        fill.merge(catalog_of("GenericSchema", "FillCat", "Wood/Pine"));
        assert_eq!(fill.category("FillCat", "GenericSchema"), Some("Wood/Pine"));
        assert!(fill.conflicts.is_empty());

        catalog.merge(catalog_of("PrismMetalSchema", "Prism-256", "Metal/Brass"));
        assert_eq!(catalog.category("Prism-256", "PrismMetalSchema"), None);
    }
}
