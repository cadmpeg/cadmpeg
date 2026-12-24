// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of a single `.f3d` to the source documents
//! that its reference table names
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ExternalDocument;

use super::Followed;
use crate::container::ContainerScan;
use crate::design::decode::external_derive::{decode_external_derives, DesignExternalDerive};
use crate::loss::F3dLossCode;
use crate::xref::{document_definition_id, message_name, XrefTable};

/// The name that a message gives the decoded document.
const ROOT: &str = "the document";

/// Resolves each derive record of the document `scan` to the source document
/// that its reference table names. A record or a table that does not read
/// leaves the derive without a source, which its feature reports.
pub(in crate::f3z) fn resolve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Followed, CodecError> {
    if ctx.depth() != DecodeDepth::Design || !ctx.wants(Product::ModelingHistory) {
        return Ok(Followed::default());
    }
    let derives = match decode_external_derives(scan) {
        Ok(derives) if derives.is_empty() => return Ok(Followed::default()),
        Ok(derives) => derives,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(Followed::default()),
    };
    let table = match crate::xref::decode(ctx, scan, &mut Vec::new()) {
        Ok(Some(table)) => table,
        Ok(None) => return Ok(Followed::default()),
        Err(failure) if matches!(failure.error, CodecError::ResourceLimit(_)) => {
            return Err(failure.error);
        }
        Err(_) => return Ok(Followed::default()),
    };
    Ok(follow(derives, &table))
}

/// The path of the one source document whose derived references in `table` have
/// the Design asset GUID `guid`.
fn source_path<'a>(table: &'a XrefTable, guid: &str) -> Option<&'a str> {
    let mut paths = table
        .derived_references
        .iter()
        .filter(|reference| {
            table
                .derived_assets
                .get(&reference.ordinal)
                .is_some_and(|asset| asset.eq_ignore_ascii_case(guid))
        })
        .map(|reference| reference.relative_path.as_str());
    let path = paths.next()?;
    paths.all(|other| other == path).then_some(path)
}

/// The definitions that the links of `features` name.
fn linked_definitions(features: &[Feature]) -> BTreeSet<ProductDefinitionId> {
    let mut linked = BTreeSet::new();
    for feature in features {
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        linked.extend(link.document.iter().map(|named| named.definition.clone()));
        if let Some(Picks::Named(picks)) = link.source.as_ref().map(|source| &source.picks) {
            linked.extend(
                picks
                    .as_slice()
                    .iter()
                    .filter_map(|pick| match &pick.context {
                        Some(PickContext::Definition(named)) => Some(named.definition.clone()),
                        _ => None,
                    }),
            );
        }
    }
    linked
}

fn follow(derives: Vec<DesignExternalDerive>, table: &XrefTable) -> Followed {
    let mut followed = Followed {
        root: ROOT.to_owned(),
        ..Followed::default()
    };
    let mut resolved = Vec::new();
    for derive in derives {
        let Some(path) = source_path(table, &derive.source_asset_guid) else {
            continue;
        };
        followed
            .identities
            .entry(path.to_owned())
            .or_insert_with(|| ExternalDocument {
                path: NonBlankString::new(path),
                ..table.documents.get(path).cloned().unwrap_or_default()
            });
        resolved.push((derive, path.to_owned()));
    }
    if !resolved.is_empty() {
        followed.documents = BTreeMap::from([(ROOT.to_owned(), resolved)]);
    }
    followed
}

/// Links the derives of `decoded` to the external definitions of their source
/// documents. A definition has the version that the reference table names. A
/// loss reports that no stored field ties the results of the derive to it. A
/// source document that no feature links gets neither.
pub(in crate::f3z) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    followed: &Followed,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    if followed.documents.is_empty() {
        return Ok(());
    }
    let held = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect::<BTreeSet<_>>();
    super::apply(
        ctx,
        token,
        &mut decoded.ir,
        followed,
        &mut decoded.body.losses,
        &mut decoded.body.notes,
    )?;
    let linked = linked_definitions(&decoded.ir.design.features);
    decoded
        .ir
        .model
        .product_definitions
        .retain(|definition| held.contains(&definition.id) || linked.contains(&definition.id));
    for (derive, path) in followed.documents.values().flatten() {
        if linked.contains(&document_definition_id(path))
            && followed
                .identities
                .get(path)
                .is_some_and(|document| document.version.is_some())
        {
            let known = followed.identities.keys().map(String::as_str);
            decoded
                .body
                .losses
                .push(F3dLossCode::FeatureDeriveSourceVersionAssumed.note(format!(
                    "derive record {}: the reference table names a version of the source document {}, and the results that the derive stores can come from an earlier version (DR-1181).",
                    derive.record_index,
                    message_name(path, known)
                )));
        }
    }
    decoded.ir.finalize();
    Ok(())
}

#[cfg(test)]
mod tests;
