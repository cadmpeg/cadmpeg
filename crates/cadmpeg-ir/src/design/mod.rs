// SPDX-License-Identifier: Apache-2.0
//! CADIR v11 design layer.
//!
//! The design root's records: scopes, containers, features, parameters,
//! spreadsheets, programs, configurations, arrangements, publications, and
//! evaluations, and the foundation types they share with process records and
//! model-class targets: the v11 identities, references to entities and
//! states, structured names, selections, constructions, expressions,
//! dimensions, units, and the shared option types of the feature vocabulary.
//!
//! Each type has the wire form of §2.5 of the CADIR v11 specification. Read one
//! design value with [`read::from_str`]; read a whole CADIR document with
//! [`crate::CadIr::read`].

pub mod anchored;
pub mod configuration;
pub mod configuration_rules;
pub mod construction;
pub mod container;
pub mod curve_points;
pub mod dimension;
pub mod evaluation;
pub mod expr;
pub mod expr_eval;
pub mod feature;
mod identity_rewrite;
pub mod ids;
pub mod motion;
pub mod names;
pub mod ops;
pub mod options;
pub mod outputs;
pub mod parameter;
pub mod program;
#[doc(hidden)]
pub mod projection;
pub mod read;
pub mod refs;
pub mod regions;
pub mod route;
pub mod scope;
pub mod selection;
pub mod sketch_measure;
pub mod spreadsheet;
#[doc(hidden)]
pub mod state_chain;
pub mod stated_relation;
pub mod timeline;
pub mod units;
pub mod walk;
pub mod weld;

#[cfg(test)]
pub(crate) mod tests;
