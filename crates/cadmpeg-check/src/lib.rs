// SPDX-License-Identifier: Apache-2.0
//! Validation of [`cadmpeg_ir::CadIr`] models.
//!
//! [`validate::validate_neutral`] runs the part 10 rules on a whole document,
//! and the admission routes of [`validate::admit`] run named subsets of them
//! on candidate or in-progress IR. Decoders build a model in a
//! `draft::ModelDraft` and admit it through those routes. An
//! [`edit::Editor`] applies the operations of `cadmpeg_ir::changes` and
//! refuses one whose result adds an Error finding.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[doc(hidden)]
pub mod checkpoint;
#[doc(hidden)]
pub mod draft;
pub mod edit;
pub mod validate;

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod integration_tests;
