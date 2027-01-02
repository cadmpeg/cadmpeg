// SPDX-License-Identifier: Apache-2.0
//! Shared Siemens JT (ISO 14306) framing, decompression, scene-graph element,
//! and topological mesh decoders.
//!
//! Host codecs (`cadmpeg-codec-jt` for standalone `.jt` files and
//! `cadmpeg-codec-nx` for embedded `/Root/UG_PART/DisplayJT` documents) share
//! these parsers while keeping their own container framing, native record
//! identities, and loss vocabularies.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

macro_rules! propagate_resource {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        }
    };
}

pub mod container;
pub mod elements;
/// Byte-offset constants generated from `docs/layouts/jt.toml`.
mod layout;
pub mod mesh;
pub mod packet_role;
pub mod packets;
pub mod topology;
pub mod version;
