// SPDX-License-Identifier: Apache-2.0
//! The product definition that owns a feature.

use cadmpeg_ir::ids::ProductDefinitionId;
use serde::Serialize;

/// The product definition that owns the feature of a scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignScopeOwner {
    /// The definition that stands for the document.
    Document,
    Component(ProductDefinitionId),
}
