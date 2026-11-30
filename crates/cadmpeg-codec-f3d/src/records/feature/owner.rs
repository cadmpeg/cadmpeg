// SPDX-License-Identifier: Apache-2.0
//! The product definition that owns a feature.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use serde::Serialize;

/// The product definition that owns the feature of a scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignScopeOwner {
    /// The definition that stands for the document.
    Document,
    Component(ProductDefinitionId),
}

rewrite_native_enum!(DesignScopeOwner, []; {
    Document,
    Component(definition),
}; native component);

fn component(
    ctx: &DecodeContext<'_>,
    value: &mut serde_json::Value,
    map: &mut IdentityMap<'_>,
) -> Result<(), CodecError> {
    match value.get_mut("value") {
        Some(definition) => ProductDefinitionId::rewrite_native_value(ctx, definition, map),
        None => Ok(()),
    }
}
