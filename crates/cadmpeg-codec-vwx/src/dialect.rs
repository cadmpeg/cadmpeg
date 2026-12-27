// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::ids::ProductDefinitionId;

pub(crate) mod registry_ids;

use self::registry_ids::VWX_DOCUMENT;

pub(crate) fn layers(
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(VWX_DOCUMENT);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("vwx", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}
