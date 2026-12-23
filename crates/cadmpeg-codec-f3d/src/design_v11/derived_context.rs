// SPDX-License-Identifier: Apache-2.0
//! The link of a derived feature to the source document that its
//! `DerivedContext` record names (f3d.md §1.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::selection::DefinitionRef;
use cadmpeg_ir::ids::{IdentityKey, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::CadIr;

use super::timeline::Projected;
use crate::ids::native_stream;
use crate::records::feature::derived_context::DesignDerivedContext;

/// The derive records by stream and record index.
pub(super) type Contexts<'a> = HashMap<(&'a str, u32), &'a DesignDerivedContext>;

pub(super) fn index(contexts: &[DesignDerivedContext]) -> Contexts<'_> {
    contexts
        .iter()
        .filter_map(|context| Some(((native_stream(&context.id)?, context.record_index), context)))
        .collect()
}

/// The definition of the source document of `context`: one for each asset and
/// name, so that the derives of one document at one version share it.
fn definition_id(context: &DesignDerivedContext) -> ProductDefinitionId {
    let asset = context.source_asset.as_deref().unwrap_or("-");
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "derive", "document"),
        IdentityKey::encode_segment(&format!("{asset} {}", context.source_name)),
    )
}

fn definition(context: &DesignDerivedContext) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        definition_id(context),
        Storage::External(ExternalDocument {
            document_id: context
                .source_asset
                .as_deref()
                .and_then(NonBlankString::new),
            version: context
                .source_version_urn
                .as_deref()
                .and_then(NonBlankString::new),
            ..ExternalDocument::default()
        }),
    );
    definition.source_name = Some(context.source_name.clone());
    definition
}

/// The link of the derive operation `context` to its source document: to the
/// source bodies where the record names one in that document for each scope,
/// and to the document alone where the record names no body. `None` where a
/// body belongs to another document or only some scopes name one.
pub(super) fn link(context: &DesignDerivedContext) -> Option<Link> {
    let bodies = context
        .scopes
        .iter()
        .filter_map(|scope| scope.source_body)
        .collect::<Vec<_>>();
    let definition = definition_id(context);
    let source = if bodies.is_empty() {
        None
    } else if bodies.len() == context.scopes.len()
        && bodies.iter().all(|body| body.in_source_document)
    {
        let records = bodies
            .iter()
            .map(|body| body.record_index)
            .collect::<Vec<_>>();
        Some(crate::f3z::derives::source_selection(
            &records,
            &[],
            &definition,
        )?)
    } else {
        return None;
    };
    Some(Link {
        document: source.is_none().then_some(DefinitionRef {
            definition,
            configuration: None,
        }),
        source,
        transform: None,
        scale: None,
        associative: Some(true),
        state: None,
        native_ref: native_record_id(context.id.clone()),
    })
}

/// State the timeline item of each derive record without a scope as a link
/// that stores no bodies.
pub(super) fn link_items(documents: &mut BTreeMap<String, Projected>, contexts: &Contexts<'_>) {
    for projected in documents.values_mut() {
        for feature in &mut projected.features {
            let FeatureOperation::Native {
                native_options,
                source_settings,
                ..
            } = &feature.definition.operation
            else {
                continue;
            };
            let Some(link) = projected
                .items
                .get(&feature.id)
                .and_then(|(stream, record)| {
                    contexts.get(&(stream.as_str(), u32::try_from(*record).ok()?))
                })
                .filter(|context| context.scopes.is_empty())
                .and_then(|context| link(context))
            else {
                continue;
            };
            feature.definition.operation = FeatureOperation::Stored {
                bodies: None,
                tessellations: Vec::new(),
                origin: StoredOrigin::Linked(Box::new(link)),
                native_options: native_options.clone(),
                source_settings: source_settings.clone(),
            };
        }
    }
}

fn linked<'a>(feature: &'a Feature) -> Option<&'a str> {
    match &feature.definition.operation {
        FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } => link
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        _ => None,
    }
}

/// Add the external definition of the source document of each derive record
/// that a feature of `ir` links to.
pub(super) fn define(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    contexts: &[DesignDerivedContext],
) -> Result<(), CodecError> {
    if contexts.is_empty() {
        return Ok(());
    }
    let named = ir
        .design
        .features
        .iter()
        .filter_map(linked)
        .collect::<BTreeSet<_>>();
    let added = contexts
        .iter()
        .filter(|context| named.contains(context.id.as_str()))
        .map(definition)
        .collect::<Vec<_>>();
    for definition in added {
        if ir
            .model
            .product_definitions
            .iter()
            .all(|known| known.id != definition.id)
        {
            ctx.charge_entities(1, "F3D derive source definition")?;
            ir.model.product_definitions.push(definition);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
