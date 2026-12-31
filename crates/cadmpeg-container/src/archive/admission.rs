// SPDX-License-Identifier: Apache-2.0
//! Caller-specific ZIP footer resource admission.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use cadmpeg_core::decode::{u64_from_index, View};

use super::locate::{candidates, footer, Uncharged};
use super::records::LocalHeader;

impl super::ArchiveSnapshot<'_> {
    /// Admits a ZIP with a local header where an end record that ends the ZIP
    /// declares a single-disk directory, and each such directory is within the
    /// caller limits.
    pub fn admit_directory(root: View<'_>, members_limit: u64, directory_limit: u64) -> Option<()> {
        let bytes = root.window();
        if !bytes.starts_with(&LocalHeader::SIGNATURE) {
            return None;
        }
        let (start, tail) = footer(bytes);
        let (candidates, mut records) = candidates(tail, start);
        let mut admitted = None;
        for candidate in &candidates {
            let Ok(claim) = candidate.claim(&mut Uncharged(bytes), &mut records);
            let Some(claim) = claim.filter(|claim| {
                claim.on_one_disk
                    && claim
                        .position
                        .checked_add(claim.size)
                        .is_some_and(|end| end <= u64_from_index(bytes.len()))
            }) else {
                continue;
            };
            let wide_record = candidate
                .locator()
                .map_or(Some(0), |locator| locator.checked_sub(claim.end))?;
            if claim.entries > members_limit || claim.size.max(wide_record) > directory_limit {
                return None;
            }
            admitted = Some(());
        }
        admitted
    }
}

#[cfg(test)]
mod tests;
