// SPDX-License-Identifier: Apache-2.0
//! Bounded byte decoding primitives shared by cadmpeg codecs.

#[doc(hidden)]
pub mod absent_key;
pub mod bytes;
pub mod container;
pub mod convert;
pub mod decode;
pub mod dialect;
#[doc(hidden)]
pub mod distinct_keys;
pub mod error;
#[doc(hidden)]
pub mod finite_json;
pub mod io;
#[doc(hidden)]
pub mod iter_wire;
mod json_macro;
pub mod parallelism;
pub mod printable;
#[doc(hidden)]
pub mod read_session;
#[doc(hidden)]
pub mod scan;
#[doc(hidden)]
pub mod serde_erase;
#[doc(hidden)]
pub mod tag_only;
#[doc(hidden)]
pub mod tagged;
pub mod target;
pub mod text;

// `#[derive(cadmpeg_derive::DeserializeTagged)]` names its reader by this path.
#[cfg(test)]
extern crate self as cadmpeg_core;

pub use container::ContainerEntry;
pub use error::CodecError;
pub use io::ReadSeek;
pub use parallelism::parallelism;
pub use roxmltree;
#[doc(hidden)]
pub use serde_json as __serde_json;
