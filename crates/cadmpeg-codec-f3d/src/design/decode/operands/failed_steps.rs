// SPDX-License-Identifier: Apache-2.0
//! The features whose computation is assumed to have failed, by the status
//! record that the tail of their scope names.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u64, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{
    local_reference_target, PLAIN_LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::ids::{native_scope, native_stream};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

use super::tail_marker::status_word;
use crate::container::ContainerScan;
use crate::metastream::IndexedRecordOffsets;

/// The status word that is read as a failed computation (DR-886).
const FAILED: u32 = 3;

/// The scopes of the features whose status word is [`FAILED`], by native id.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FailedSteps(pub(crate) BTreeSet<String>);

impl FailedSteps {
    pub(crate) fn read(
        scan: &ContainerScan<'_>,
        scopes: &[DesignParameterScope],
    ) -> Result<Self, CodecError> {
        let mut out = Self::default();
        for entry in scan
            .entries
            .iter()
            .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        {
            let Some(bytes) = scan.entry_view(&entry.name).map(View::window) else {
                continue;
            };
            let stream = native_scope(&entry.name);
            let records = scan.design_record_offsets(&entry.name)?;
            out.0.extend(
                scopes
                    .iter()
                    .filter(|scope| native_stream(&scope.id) == Some(stream.as_str()))
                    .filter(|scope| scope_status(bytes, &records, scope) == Some(FAILED))
                    .map(|scope| scope.id.clone()),
            );
        }
        Ok(out)
    }

    /// Add the scopes of `other` under the ids that `map` gives.
    pub(crate) fn merge_mapped(&mut self, other: &Self, map: impl Fn(&str) -> String) {
        self.0.extend(other.0.iter().map(|id| map(id)));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn contains(&self, scope: &str) -> bool {
        self.0.contains(scope)
    }
}

/// The word of the status record that the tail of `scope` names.
fn scope_status(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<u32> {
    let flags = index_from_u64(scope.tail_flags?.no_result_offset)?;
    let marked = flags
        .checked_sub(1)
        .filter(|&marker| bytes.get(marker) == Some(&1));
    let record = [Some(flags), marked]
        .into_iter()
        .flatten()
        .find_map(|end| {
            [
                (false, PLAIN_LOCAL_REFERENCE_LEN),
                (true, TYPED_LOCAL_REFERENCE_LEN),
            ]
            .into_iter()
            .find_map(|(typed, width)| {
                local_reference_target(bytes, end.checked_sub(width)?, typed)
            })
        })?;
    let &[at] = records.offsets(record) else {
        return None;
    };
    status_word(bytes, records, at)
}

#[cfg(test)]
mod tests;
