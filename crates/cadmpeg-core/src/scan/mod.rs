// SPDX-License-Identifier: Apache-2.0
//! Bounded feature census results and host-controlled scan budgets.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod inflate;

#[cfg(test)]
mod tests;

#[cfg(not(target_arch = "wasm32"))]
pub use crate::decode::scan_budget::SystemClock;
pub use crate::decode::scan_budget::{
    FeatureVisit, ManualClock, ScanBudget, ScanClock, ScanLimits, ScanReader, StopReason,
};
pub use inflate::InflateFraming;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Evidence about the listing's readability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum Readability {
    /// The complete feature listing was read.
    #[serde(deserialize_with = "crate::tag_only::refuse_value")]
    KnownYes,
    /// Validated evidence prevents reading the listing.
    KnownNo(String),
    /// Reading the listing needs more evidence or resources.
    Unknown(String),
}

/// One source-ordered feature-list entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureRow {
    /// Zero-based position across the scanned listing.
    pub ordinal: u64,
    /// Native feature kind, or `unknown` when the listing cannot establish it.
    pub kind: String,
}

/// Validated feature-list evidence.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureCensus {
    /// Validated total, available after the entire listing was read.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_total"
    )]
    pub total: Option<u64>,
    /// Counts of admitted rows by native kind.
    #[serde(deserialize_with = "crate::distinct_keys::btree_map")]
    pub counts_by_kind: BTreeMap<String, u64>,
    /// Rows in source order.
    pub rows: Vec<FeatureRow>,
    /// Whether every feature-list record was visited.
    pub complete: bool,
}

/// An unvalidated size claim made by the source container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredSize {
    /// Source member or table name.
    pub name: String,
    /// Declared byte length.
    pub bytes: u64,
}

/// Feature-only scan evidence, independent of design and geometry arenas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignScan {
    /// Detected format identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_format"
    )]
    pub format: Option<String>,
    /// Version established from source header bytes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_version"
    )]
    pub source_version: Option<String>,
    /// Document kind established from source header bytes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_document_kind"
    )]
    pub document_kind: Option<String>,
    /// Evidence about reading the feature listing.
    pub readability: Readability,
    /// `None` means the feature census did not start.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_census"
    )]
    pub census: Option<FeatureCensus>,
    /// Source claims kept separately from validated counts.
    pub declared_sizes: Vec<DeclaredSize>,
    /// Physical bytes charged before reads.
    pub bytes_read: u64,
    /// Refusal or framing failure that stopped this scan.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stop_reason"
    )]
    pub stop_reason: Option<StopReason>,
}

impl DesignScan {
    /// Starts an unread census for a selected format.
    pub fn new(format: Option<&str>) -> Self {
        Self {
            format: format.map(str::to_owned),
            source_version: None,
            document_kind: None,
            readability: Readability::Unknown("feature census has not started".into()),
            census: None,
            declared_sizes: Vec::new(),
            bytes_read: 0,
            stop_reason: None,
        }
    }

    /// Admits a row before allocating its retained strings and collections.
    pub fn feature(&mut self, budget: &ScanBudget<'_>, kind: &str) -> Result<(), StopReason> {
        let visit = budget.feature()?;
        self.record_feature(visit, kind)
    }

    /// Retains the row for a visit admitted before its record was read.
    pub fn record_feature(
        &mut self,
        FeatureVisit { budget }: FeatureVisit<'_>,
        kind: &str,
    ) -> Result<(), StopReason> {
        let length = crate::decode::u64_from_index(kind.len());
        let storage = length
            .checked_mul(2)
            .and_then(|n| n.checked_add(1024))
            .ok_or(StopReason::RetainedBytes)?;
        budget.retain(storage)?;
        let census = self.census.get_or_insert_with(FeatureCensus::default);
        let count = census.counts_by_kind.entry(kind.to_owned()).or_default();
        *count = count.checked_add(1).ok_or(StopReason::FeatureCount)?;
        census.rows.push(FeatureRow {
            ordinal: crate::decode::u64_from_index(census.rows.len()),
            kind: kind.to_owned(),
        });
        Ok(())
    }

    /// Records one source size claim after admitting its storage.
    pub fn declared_size(
        &mut self,
        budget: &ScanBudget<'_>,
        name: &str,
        bytes: u64,
    ) -> Result<(), StopReason> {
        budget.retain(
            crate::decode::u64_from_index(name.len())
                .checked_add(256)
                .ok_or(StopReason::RetainedBytes)?,
        )?;
        self.declared_sizes.push(DeclaredSize {
            name: name.to_owned(),
            bytes,
        });
        Ok(())
    }

    /// Marks a fully read listing, including a validated empty listing.
    pub fn complete(&mut self) {
        let census = self.census.get_or_insert_with(FeatureCensus::default);
        census.total = Some(crate::decode::u64_from_index(census.rows.len()));
        census.complete = true;
        self.readability = Readability::KnownYes;
    }

    /// Applies the final scan status while preserving an admitted prefix.
    pub fn finish(&mut self, budget: &ScanBudget<'_>, result: Result<(), StopReason>) {
        self.bytes_read = budget.bytes_read();
        let result = budget.stop_reason().map_or(result, Err);
        if let Err(reason) = result {
            if let Some(census) = &mut self.census {
                census.complete = false;
                census.total = None;
            }
            self.readability = Readability::Unknown(format!("{reason:?}"));
            self.stop_reason = Some(reason);
        }
    }
}

crate::named_optional_field!(deserialize_total, u64, "total");

crate::named_optional_field!(deserialize_format, String, "format");

crate::named_optional_field!(deserialize_source_version, String, "source_version");

crate::named_optional_field!(deserialize_document_kind, String, "document_kind");

crate::named_optional_field!(deserialize_census, FeatureCensus, "census");

crate::named_optional_field!(deserialize_stop_reason, StopReason, "stop_reason");
