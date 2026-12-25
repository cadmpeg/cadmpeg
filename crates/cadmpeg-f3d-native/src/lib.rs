// SPDX-License-Identifier: Apache-2.0
//! Internal native record, construction-history, and arena types for `cadmpeg-codec-f3d`.
//!
//! All modules are `#[doc(hidden)]` implementation details of the F3D codec family.

#[doc(hidden)]
pub mod bytes;
#[doc(hidden)]
pub mod history_records;
#[doc(hidden)]
pub mod ids;
/// Byte-offset constants generated from `docs/layouts/f3d.toml`.
mod layout;
#[doc(hidden)]
pub mod native;
#[doc(hidden)]
pub mod records;
#[doc(hidden)]
pub mod scoped;

#[cfg(test)]
mod integration_tests;
