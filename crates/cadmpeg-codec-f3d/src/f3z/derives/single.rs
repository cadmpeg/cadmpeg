// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of a single `.f3d` to the source documents
//! that its reference table names
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ExternalDocument;

use super::{unique_path, Followed};
use crate::container::ContainerScan;
use crate::design::decode::external_derive::{decode_external_derives, DesignExternalDerive};
use crate::loss::F3dLossCode;
use crate::xref::{document_definition_id, message_name, XrefTable};

const ROOT: &str = "the document";

pub(in crate::f3z) fn resolve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Followed, CodecError> {
    if ctx.depth() != DecodeDepth::Design || !ctx.wants(Product::ModelingHistory) {
        return Ok(Followed::default());
    }
    let mut unread = crate::loss::named_records::NamedRecords::default();
    let derives = readable(decode_external_derives(scan, &mut unread))?.unwrap_or_default();
    if derives.is_empty() {
        return Ok(Followed {
            unread,
            ..Followed::default()
        });
    }
    let table = match crate::xref::decode(ctx, scan, &mut Vec::new()) {
        Ok(Some(table)) => table,
        Ok(None) => {
            return Ok(Followed {
                unread,
                ..Followed::default()
            })
        }
        Err(failure) if failure.error.is_fatal() => {
            return Err(failure.error);
        }
        Err(_) => {
            return Ok(Followed {
                unread,
                ..Followed::default()
            })
        }
    };
    let mut followed = follow(derives, &table);
    followed.unread = unread;
    Ok(followed)
}

fn source_path<'a>(table: &'a XrefTable, guid: &str) -> Option<&'a str> {
    let paths = table
        .derived_references
        .iter()
        .filter(|reference| {
            table
                .derived_assets
                .get(&reference.ordinal)
                .is_some_and(|asset| asset.eq_ignore_ascii_case(guid))
        })
        .map(|reference| reference.relative_path.as_str());
    unique_path(paths)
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

pub(in crate::f3z) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    followed: &Followed,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    if followed.documents.is_empty() {
        followed.emit_unread(&mut decoded.body.losses);
        return Ok(());
    }
    let linked = super::apply(
        ctx,
        token,
        &mut decoded.ir,
        followed,
        &mut decoded.body.losses,
        &mut decoded.body.notes,
    )?;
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
