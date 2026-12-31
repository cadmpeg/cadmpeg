// SPDX-License-Identifier: Apache-2.0
//! Operations that change the design layer of a document (§4 of the CADIR v11
//! specification). Each changes one canonical fact and keeps every cache that
//! depends on it honest; `cadmpeg_check::edit::Editor` applies them and
//! refuses one whose result adds an Error finding.
//!
//! Positions, references, measures, and constructions occur throughout the
//! feature vocabulary. The helpers find them in a record's wire form, in which
//! each has one spelling (§2.5), and read the record back through its strict
//! reader after a rewrite.

mod caches;
mod configuration;
mod install;
mod members;
pub mod products;
#[doc(hidden)]
pub mod projection;
pub(crate) mod removal;
mod scope;

#[cfg(test)]
mod tests;

/// A literal value that a dimension is set to: a number in its authored
/// unit, a Boolean, or a text. An integer is a whole number with no unit.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Literal {
    /// A number in its authored unit; an empty unit is dimensionless.
    Number {
        /// The authored value.
        value: crate::scalar::FiniteReal,
        /// The authored unit.
        unit: crate::design::units::Unit,
    },
    /// A Boolean.
    Boolean(bool),
    /// A text.
    Text(String),
}

mod process;
