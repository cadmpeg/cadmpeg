// SPDX-License-Identifier: Apache-2.0
//! Lookups and derived values over a whole document.
//!
//! The record modules describe data and do not see the document that holds
//! it. What needs the document belongs here, above both.
//!
//! The resolvers read a value through the configuration that applies:
//! [`dimension_value`](crate::CadIr::dimension_value) resolves a bound
//! dimension from its parameter's cache,
//! [`is_stateless`](crate::CadIr::is_stateless) decides which features have
//! evaluations, and
//! [`effective_transform`](crate::CadIr::effective_transform),
//! [`effective_visibility`](crate::CadIr::effective_visibility),
//! [`effective_suppression`](crate::CadIr::effective_suppression), and
//! [`effective_display_color`](crate::CadIr::effective_display_color)
//! resolve an instance's placement, visibility, and colour. They read any
//! document.
//!
//! [`CadIr::design_dependencies`](crate::CadIr::design_dependencies) indexes
//! the history, dependency edges, and states for read-only queries.

pub mod body_placement;
pub mod body_reach;
pub mod carrier_display;
pub mod carrier_use;
pub mod configured;
pub mod design;
pub(crate) mod effective;
#[doc(hidden)]
pub mod entities;
pub mod followers;
pub mod formulas;
pub mod history;
pub mod instances;
pub mod joint_sides;
pub mod joint_trees;
pub mod listed;
pub mod outputs;
pub mod placed;
pub mod presence;
pub mod process;
pub(crate) mod resolve;
mod standing;
pub mod state_view;
pub mod states;
pub mod symmetric;
pub mod timeline;
pub(crate) mod wire;

use crate::design::dimension::ParameterRef;
use crate::design::ids::{
    ConfigurationId, ContainerId, FeatureId, ParameterId, ParameterProgramId,
};
use crate::design::refs::Member;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::report::check::{Finding, ValidationReport};

pub use effective::{
    CurrentDefinition, CurrentInstance, CurrentOccurrence, CurrentProducts, DisplayQueries,
    OccurrenceState, Placement, ResolvedOccurrence, ShownInstance, Shows,
};
pub(crate) use effective::{Held, Holders};
pub use entities::{ExtentIndex, GlobalRowHandle, TopologyArena};
pub use standing::{Standing, Unsettled};

/// What drives a parameter whose value cannot be set.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ParameterDrivers {
    /// Geometry determines the value: a reference dimension.
    Geometry,
    /// A parameter program sets the value.
    Program(ParameterProgramId),
    /// The expression's references, in order of first use.
    References(Vec<ParameterRef>),
}

/// Why an edit helper or a resolver refuses.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum EditError {
    /// The result of the edit holds more Error findings of a rule on a
    /// record than the document held before it: the added findings.
    #[error(
        "the edit adds {} Error finding(s) the document did not hold",
        .0.len()
    )]
    Invalid(Vec<Finding>),
    /// A finding reaches the caller's severity floor.
    #[error("validation findings reach the requested severity floor")]
    Refused(ValidationReport),
    /// Validation exceeded a resource ceiling.
    #[error("validation exceeded a resource ceiling: {0:?}")]
    ResourceLimit(cadmpeg_core::decode::ResourceLimit),
    /// Validation could not run to its end on the document or on the result
    /// of the edit.
    #[error("validation did not complete: {0}")]
    Validation(String),
    /// No feature has the id.
    #[error("no feature has the id {0}")]
    UnknownFeature(FeatureId),
    /// No design parameter has the id.
    #[error("no design parameter has the id {0}")]
    UnknownParameter(ParameterId),
    /// No configuration has the id, or it is not a configuration of the scope
    /// the edit names.
    #[error("no configuration {0} in the scope")]
    UnknownConfiguration(ConfigurationId),
    /// No design scope belongs to the definition.
    #[error("no design scope belongs to the definition {0}")]
    UnknownScope(ProductDefinitionId),
    /// No container has the id.
    #[error("no container has the id {0}")]
    UnknownContainer(ContainerId),
    /// The member is in no container.
    #[error("the member {0:?} is in no container")]
    NotAMember(Member),
    /// The records to insert are not one new member and the records it owns.
    #[error("the records are not one member and what it owns: {0}")]
    NotOneMember(String),
    /// The document already holds a record with the id.
    #[error("the document already holds the id {0}")]
    DuplicateId(String),
    /// The index is past the end of the ordered container.
    #[error("index {index} is past the end of container {container}")]
    IndexOutOfRange {
        /// The container.
        container: ContainerId,
        /// The index.
        index: usize,
    },
    /// Records the removal keeps name a record it deletes by id: the
    /// referring records.
    #[error("kept records name a deleted record: {0:?}")]
    Referenced(Vec<String>),
    /// The removal would delete a feature that creates occurrences (§6.7,
    /// Existence), which a removal keeps.
    #[error("feature {feature} creates the occurrences {occurrences:?}, which a removal keeps")]
    CreatesOccurrences {
        /// The feature.
        feature: FeatureId,
        /// The occurrences it creates.
        occurrences: Vec<OccurrenceId>,
    },
    /// The parameter's value is not set by a literal: it is `Driven`,
    /// `Assigned`, or its expression references other parameters.
    #[error("parameter {parameter} is driven: {drivers:?}")]
    DrivenParameter {
        /// The parameter.
        parameter: ParameterId,
        /// What drives it.
        drivers: ParameterDrivers,
    },
    /// The value does not have the parameter's declared kind, or the
    /// expression does not type-check (§5.13).
    #[error("the value of parameter {parameter} does not have its kind: {reason}")]
    KindMismatch {
        /// The parameter.
        parameter: ParameterId,
        /// What differs.
        reason: String,
    },
    /// The parameter's cache does not read as the dimension's value type.
    #[error("the cache of parameter {parameter} is not a value of the dimension: {reason}")]
    DimensionValue {
        /// The parameter.
        parameter: ParameterId,
        /// What differs.
        reason: String,
    },
    /// The document does not state the record in full, and the edit or the
    /// value needs what it leaves out (§5.1, §5.2, §5.11): the record.
    #[error("the document does not state {0} in full")]
    Unstated(String),
    /// A configuration is its own ancestor through its parents.
    #[error("configuration {0} is its own ancestor")]
    ConfigurationCycle(ConfigurationId),
    /// The configuration is not in the design, or is a configuration of
    /// another scope than the one the resolver names (§5.11).
    #[error("configuration {configuration} is no configuration of the scope {scope}")]
    ConfigurationNotInScope {
        /// The configuration.
        configuration: ConfigurationId,
        /// The scope.
        scope: ProductDefinitionId,
    },
    /// A configuration's parent belongs to another scope (§5.11).
    #[error("the parent {parent} of configuration {configuration} is of another scope")]
    ParentInOtherScope {
        /// The configuration whose parent chain is resolved.
        configuration: ConfigurationId,
        /// The ancestor of another scope.
        parent: ConfigurationId,
    },
    /// An override of a configuration names a parameter, feature, or
    /// occurrence that the scope does not hold (§5.11).
    #[error("configuration {configuration} overrides {target}, which the scope does not hold")]
    OverrideTargetMissing {
        /// The configuration that states the override.
        configuration: ConfigurationId,
        /// The id of the missing record.
        target: String,
    },
    /// A rewritten record does not read back, or an id could not be minted.
    #[error("a record does not read back after the edit: {0}")]
    Malformed(String),
}

pub(crate) fn malformed(error: impl std::fmt::Display) -> EditError {
    EditError::Malformed(error.to_string())
}
