// SPDX-License-Identifier: Apache-2.0
//! The PNG preview that a classic or VFF file holds.

pub(crate) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

// resource-cap: MAX_THUMBNAIL_BYTES = 2
pub(crate) const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;
