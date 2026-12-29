// SPDX-License-Identifier: Apache-2.0
//! Bounded schema reader for CATIA PMI.

use cadmpeg_core::decode::index_from_u32;

use crate::native::CatiaCatalog;

pub(super) fn entry(catalog: &CatiaCatalog, index: u32) -> Option<&str> {
    let entry = catalog.entries.get(index_from_u32(index))?;
    (entry.ordinal == index).then_some(entry.value.as_str())
}
