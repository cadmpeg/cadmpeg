// SPDX-License-Identifier: Apache-2.0
//! The lost references that the status record of a selection names.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::tail_marker::{status_references, tail_status};
use crate::container::ContainerScan;
use crate::layout::lost_reference_record_prefix as lost_record;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::ids::native_scope;
use std::collections::{BTreeMap, BTreeSet};

/// The type of a record that a status record references.
const REFERENCE_TYPE_GUID: &str = "1ABFB679-C79B-4F24-AD6C-215A7DCE1AC4";
const LOST_SUFFIX: &str = "_REFERENCE_LOST";
const CACHE_SUFFIX: &str = "_USE_CACHE";
pub(super) const PROFILE_REFERENCE_LOST: &str = "PROFILE_REFERENCE_LOST";

/// The markers of the lost references of each selection, by selection record.
type Selections<T> = BTreeMap<u32, BTreeSet<T>>;

/// The selections whose reference the design lost, by Design stream.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct LostReferences(BTreeMap<String, Selections<String>>);

impl LostReferences {
    pub(crate) fn read(scan: &ContainerScan<'_>) -> Result<Self, CodecError> {
        let mut out = Self::default();
        for entry in scan
            .entries
            .iter()
            .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        {
            let Some(bytes) = scan.entry_view(&entry.name).map(View::window) else {
                continue;
            };
            if memchr::memmem::find(bytes, LOST_SUFFIX.as_bytes()).is_none() {
                continue;
            }
            let records = scan.design_record_offsets(&entry.name)?;
            let selections = lost_selections(bytes, &records)
                .into_iter()
                .map(|(record, markers)| (record, markers.into_iter().map(str::to_owned).collect()))
                .collect::<Selections<String>>();
            if !selections.is_empty() {
                out.0.insert(native_scope(&entry.name), selections);
            }
        }
        Ok(out)
    }

    /// Add the selections of `other` under the stream names that `map` gives.
    pub(crate) fn merge_mapped(&mut self, other: Self, map: impl Fn(&str) -> String) {
        for (stream, selections) in other.0 {
            self.0.entry(map(&stream)).or_default().extend(selections);
        }
    }

    /// Whether the selection `record` of `stream` uses the geometry that the
    /// design cached for the lost entity.
    pub(crate) fn uses_cache(&self, stream: &str, record: u32) -> bool {
        self.of_stream(stream)
            .and_then(|selections| selections.get(&record))
            .is_some_and(|markers| markers.iter().any(|marker| marker.ends_with(CACHE_SUFFIX)))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn of_stream(&self, stream: &str) -> Option<&BTreeMap<u32, BTreeSet<String>>> {
        self.0.get(stream)
    }

    /// Whether the selection `record` of `stream` has no entity: the design lost
    /// its reference and uses no cached geometry for it.
    pub(crate) fn selects_nothing(&self, stream: &str, record: u32) -> bool {
        self.of_stream(stream)
            .and_then(|selections| selections.get(&record))
            .is_some_and(|markers| markers.iter().all(|marker| marker.ends_with(LOST_SUFFIX)))
    }
}

fn lost_selections<'a>(bytes: &'a [u8], records: &IndexedRecordOffsets) -> Selections<&'a str> {
    let statuses = records
        .records()
        .filter_map(|(status, offsets)| {
            let markers = offsets
                .iter()
                .flat_map(|&at| lost_references(bytes, records, at))
                .map(|(_, marker)| marker)
                .collect::<BTreeSet<_>>();
            (!markers.is_empty()).then_some((status, markers))
        })
        .collect::<Selections<&str>>();
    if statuses.is_empty() {
        return Selections::new();
    }
    let tails = records
        .records()
        .filter_map(|(selection, offsets)| {
            let &start = offsets.first()?;
            Some((selection, tail_status(bytes, records, start, selection)))
        })
        .collect::<Vec<_>>();
    let named = tails
        .iter()
        .filter_map(|(_, status)| *status)
        .collect::<BTreeSet<_>>();
    tails
        .into_iter()
        .filter_map(|(selection, status)| {
            let status = match status {
                Some(status) => status,
                None => selection
                    .checked_add(2)
                    .filter(|status| !named.contains(status))?,
            };
            Some((selection, statuses.get(&status)?.clone()))
        })
        .collect()
}

/// The lost-reference records that the status record at `status_at` names,
/// each with its marker.
pub(super) fn lost_references<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    status_at: usize,
) -> Vec<(u32, &'a str)> {
    let mut lost = Vec::new();
    for (target, type_guid) in status_references(bytes, records, status_at).unwrap_or_default() {
        if type_guid.is_some_and(|guid| !guid.eq_ignore_ascii_case(REFERENCE_TYPE_GUID)) {
            continue;
        }
        let Ok(target) = u32::try_from(target) else {
            continue;
        };
        let marker = records
            .offsets(target)
            .iter()
            .find_map(|&at| lost_marker(bytes, at));
        if let Some(reference) = marker.map(|marker| (target, marker)) {
            if !lost.contains(&reference) {
                lost.push(reference);
            }
        }
    }
    lost
}

fn lost_marker(bytes: &[u8], record_at: usize) -> Option<&str> {
    let record = bytes.get(record_at..)?;
    if record.get(lost_record::ZERO_RUN_14..lost_record::MARKER_LENGTH)? != [0; 14] {
        return None;
    }
    let (marker, _) =
        lp_ascii_filtered_view(record, lost_record::MARKER_LENGTH, 1..=255, |byte| {
            byte.is_ascii_uppercase() || *byte == b'_'
        })?;
    marker
        .strip_suffix(CACHE_SUFFIX)
        .unwrap_or(marker)
        .ends_with(LOST_SUFFIX)
        .then_some(marker)
}

#[cfg(test)]
mod tests;
