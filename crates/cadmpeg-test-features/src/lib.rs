// SPDX-License-Identifier: Apache-2.0
//! No code: this crate's manifest turns on the dependency features that a
//! workspace test build selects. Each workspace crate has it as a
//! dev-dependency, so `cargo test -p <crate>` reuses the crates that a
//! workspace test build compiled.
//!
//! Cargo's unstable `resolver.feature-unification = "workspace"` does the same
//! without this crate.
