// SPDX-License-Identifier: Apache-2.0
//! Bounded byte-decoding primitives, address-space views, resource limits,
//! dialect metadata, and [`CodecError`] shared across cadmpeg codecs.
//!
//! Core entry points live in [`decode`] (arenas, contexts, resource policies,
//! and bounded [`decode::View`] slices), [`bytes`] and [`io`] (readers),
//! [`dialect`] and [`target`] (format/dialect identity and write targets), and
//! [`container`] ([`ContainerEntry`] metadata).

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[doc(hidden)]
pub mod absent_key;
pub mod agreement;
pub mod body_count;
pub mod bytes;
pub mod collections;
pub mod container;
pub mod convert;
pub mod decode;
pub mod dialect;
#[doc(hidden)]
pub mod digest_stream;
#[doc(hidden)]
pub mod distinct_keys;
pub mod ends;
pub mod error;
#[doc(hidden)]
pub mod finite_json;
pub mod graph;
pub mod image;
pub mod io;
#[doc(hidden)]
pub mod iter_wire;
mod json_macro;
pub mod matching;
pub mod mfc_string;
pub mod nonempty;
pub mod parallelism;
pub mod printable;
#[doc(hidden)]
pub mod read_session;
#[doc(hidden)]
pub mod scan;
#[cfg(any(test, feature = "schema"))]
#[doc(hidden)]
pub mod schema_docs;
#[doc(hidden)]
pub mod serde_erase;
mod space;
#[doc(hidden)]
pub mod tag_only;
#[doc(hidden)]
pub mod tagged;
pub mod target;
pub mod text;
pub mod xml;

#[cfg(test)]
extern crate self as cadmpeg_core;

pub use container::ContainerEntry;
pub use error::CodecError;
pub use io::ReadSeek;
pub use parallelism::parallelism;
pub use roxmltree;
#[doc(hidden)]
pub use serde_json as __serde_json;
