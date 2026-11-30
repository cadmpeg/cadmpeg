// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of the model root to the source documents
//! the archive packs
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::selection::DefinitionRef;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use serde::Deserialize;

use super::F3zSession;
use crate::design::decode::external_derive::{decode_external_derives, DesignExternalDerive};
use crate::loss::F3dLossCode;

/// The derive records of one archive member and the members its Redirections
/// table lists as derived sources.
struct Document {
    asset_guid: Option<String>,
    derives: Vec<DesignExternalDerive>,
    sources: Vec<String>,
}

/// One derive record of the model root and the archive member it names.
pub(super) struct FollowedDerive {
    derive: DesignExternalDerive,
    /// Archive member of the source document.
    path: String,
    /// Edges `(deriving member, source member)` the source document reaches
    /// through its own derive records.
    chain: Vec<(String, String)>,
}

/// The derive records of the model root that resolve to archive members.
#[derive(Default)]
pub(super) struct Followed {
    derives: Vec<FollowedDerive>,
    documents: BTreeMap<String, ExternalDocument>,
}

/// A scope row of the Design stream, as far as the join reads it.
#[derive(Deserialize)]
struct ScopeRow {
    id: String,
    record_index: u64,
}

fn read_document(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    path: &str,
) -> Result<Option<Document>, CodecError> {
    let read = session
        .archive
        .with_member_scan(&session.scan, path, |scan| {
            let derives = decode_external_derives(scan)?;
            let sources = match crate::xref::decode(ctx, scan, &mut Vec::new()) {
                Ok(Some(table)) => table
                    .derived_references
                    .iter()
                    .map(|row| row.relative_path.as_str().to_owned())
                    .collect(),
                Ok(None) => Vec::new(),
                Err(failure) => return Err(failure.error),
            };
            Ok(Document {
                asset_guid: scan.design_asset_guid().map(str::to_owned),
                derives,
                sources,
            })
        });
    match read {
        Ok(document) => Ok(Some(document)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// The member among `candidates` whose Design asset GUID is `guid`.
fn locate(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    cache: &mut BTreeMap<String, Option<Document>>,
    candidates: &[String],
    guid: &str,
) -> Result<Option<String>, CodecError> {
    for path in candidates {
        if !cache.contains_key(path) {
            let document = read_document(ctx, session, path)?;
            cache.insert(path.clone(), document);
        }
        let matches = cache
            .get(path)
            .and_then(Option::as_ref)
            .and_then(|document| document.asset_guid.as_deref())
            .is_some_and(|asset| asset.eq_ignore_ascii_case(guid));
        if matches {
            return Ok(Some(path.clone()));
        }
    }
    Ok(None)
}

/// Resolves each derive record of the model root to the archive member that
/// holds its source document, and that member's own derive sources in turn.
pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
) -> Result<Followed, CodecError> {
    let mut followed = Followed::default();
    let Some(root) = read_document(ctx, session, &session.model_root)? else {
        return Ok(followed);
    };
    let mut cache = BTreeMap::new();
    for derive in &root.derives {
        let Some(path) = locate(
            ctx,
            session,
            &mut cache,
            &root.sources,
            &derive.source_asset_guid,
        )?
        else {
            continue;
        };
        let mut visited = BTreeSet::from([session.model_root.clone(), path.clone()]);
        let mut pending = vec![path.clone()];
        let mut chain = Vec::new();
        while let Some(from) = pending.pop() {
            let (derives, sources) = match cache.get(&from).and_then(Option::as_ref) {
                Some(document) => (document.derives.clone(), document.sources.clone()),
                None => continue,
            };
            for next in &derives {
                let Some(to) = locate(ctx, session, &mut cache, &sources, &next.source_asset_guid)?
                else {
                    continue;
                };
                if visited.insert(to.clone()) {
                    chain.push((from.clone(), to.clone()));
                    pending.push(to);
                }
            }
        }
        let members = std::iter::once(&path).chain(chain.iter().map(|(_, to)| to));
        for member in members {
            let identity = session
                .document_identity(member)
                .cloned()
                .unwrap_or_default();
            followed.documents.insert(
                member.clone(),
                ExternalDocument {
                    path: NonBlankString::new(member.as_str()),
                    ..identity
                },
            );
        }
        followed.derives.push(FollowedDerive {
            derive: derive.clone(),
            path,
            chain,
        });
    }
    Ok(followed)
}

fn scope_ids(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<u64, String>, CodecError> {
    let Some(namespace) = ir.native.namespace("f3d") else {
        return Ok(BTreeMap::new());
    };
    let rows: Vec<ScopeRow> = namespace
        .arena_as_for_decode(ctx, "design_parameter_scopes")
        .map_err(CodecError::from)?;
    Ok(rows
        .into_iter()
        .map(|row| (row.record_index, row.id))
        .collect())
}

/// Gives each followed source an external definition and links the stored
/// feature of each derive scope to it.
pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    followed: &Followed,
    losses: &mut Vec<LossNote>,
    notes: &mut Vec<String>,
) -> Result<(), CodecError> {
    if followed.derives.is_empty() {
        return Ok(());
    }
    let mut definitions = BTreeMap::new();
    for (path, document) in &followed.documents {
        let id = crate::xref::document_definition_id(path);
        if !ir
            .model
            .product_definitions
            .iter()
            .any(|definition| definition.id == id)
        {
            ctx.charge_entities(1, "F3Z derive source definition")?;
            ir.model.product_definitions.push(ProductDefinition::new(
                id.clone(),
                Storage::External(document.clone()),
            ));
        }
        definitions.insert(path.clone(), id);
    }
    let scopes = scope_ids(ctx, ir)?;
    for item in &followed.derives {
        let Some(definition) = definitions.get(&item.path) else {
            continue;
        };
        let wanted = item
            .derive
            .scope_records
            .iter()
            .filter_map(|record| scopes.get(record))
            .collect::<Vec<_>>();
        let mut linked = 0usize;
        for feature in &mut ir.design.features {
            let Some(native_ref) = feature.native_ref.clone() else {
                continue;
            };
            if !wanted.iter().any(|scope| **scope == native_ref) {
                continue;
            }
            let FeatureOperation::Stored { origin, .. } = &mut feature.definition.operation else {
                continue;
            };
            if !matches!(origin, StoredOrigin::Base {}) {
                continue;
            }
            *origin = StoredOrigin::Linked(Box::new(Link {
                source: None,
                document: Some(DefinitionRef {
                    definition: definition.clone(),
                    configuration: None,
                }),
                transform: None,
                scale: None,
                associative: Some(true),
                state: None,
                native_ref: Some(native_ref.clone()),
            }));
            linked += 1;
            losses.retain(|loss| {
                loss.code != F3dLossCode::FeatureDerivedBaseUnresolved.kind()
                    || !loss.message.starts_with(native_ref.as_str())
            });
        }
        let chain = item
            .chain
            .iter()
            .map(|(from, to)| format!("{from} -> {to}"))
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(format!(
            "derive record {} ({}) follows member {} ({}): {} result entit(ies), {} source element(s), {} stored feature(s) linked{}",
            item.derive.record_index,
            item.derive.derived_name,
            item.path,
            item.derive.source_name,
            item.derive.result_count,
            item.derive.source_count,
            linked,
            if chain.is_empty() {
                String::new()
            } else {
                format!("; derive chain {chain}")
            }
        ));
    }
    Ok(())
}
