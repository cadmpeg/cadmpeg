// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of the model root to the source documents
//! the archive packs
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickContext, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::ids::ProductDefinitionId;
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

/// The derive records of the model root and of the members it reaches through
/// derives, with the archive member each names.
#[derive(Default)]
pub(super) struct Followed {
    /// The model root's member path.
    root: String,
    /// The derive records of each member that holds one, with the target
    /// member of each, by member path.
    documents: BTreeMap<String, Vec<(DesignExternalDerive, String)>>,
    /// The identity of each followed source member.
    identities: BTreeMap<String, ExternalDocument>,
    /// The definition and placement scope of each source member that the
    /// merge read.
    merged: BTreeMap<String, (ProductDefinitionId, String)>,
}

impl Followed {
    /// The followed source members, in path order.
    pub(super) fn member_paths(&self) -> Vec<String> {
        self.identities.keys().cloned().collect()
    }

    /// Records the definition and scope the merge gave the member `path`.
    pub(super) fn record_merged(
        &mut self,
        path: &str,
        definition: ProductDefinitionId,
        scope: String,
    ) {
        self.merged.insert(path.to_owned(), (definition, scope));
    }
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

/// Resolves each derive record of the model root, and of each member it
/// reaches, to the archive member that holds its source document.
pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
) -> Result<Followed, CodecError> {
    let root = session.model_root.clone();
    let mut followed = Followed {
        root: root.clone(),
        ..Followed::default()
    };
    let mut cache = BTreeMap::new();
    let document = read_document(ctx, session, &root)?;
    cache.insert(root.clone(), document);
    let mut visited = BTreeSet::from([root.clone()]);
    let mut pending = vec![root];
    while let Some(from) = pending.pop() {
        let (derives, sources) = match cache.get(&from).and_then(Option::as_ref) {
            Some(document) => (document.derives.clone(), document.sources.clone()),
            None => continue,
        };
        for derive in derives {
            let Some(to) = locate(
                ctx,
                session,
                &mut cache,
                &sources,
                &derive.source_asset_guid,
            )?
            else {
                continue;
            };
            followed
                .documents
                .entry(from.clone())
                .or_default()
                .push((derive, to.clone()));
            if visited.insert(to.clone()) {
                let identity = session.document_identity(&to).cloned().unwrap_or_default();
                followed.identities.insert(
                    to.clone(),
                    ExternalDocument {
                        path: NonBlankString::new(to.as_str()),
                        ..identity
                    },
                );
                pending.push(to);
            }
        }
    }
    Ok(followed)
}

/// The derive scopes of the Design streams by the placement scope of their
/// member (`None` for the root) and record index.
fn scope_ids(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<Option<String>, BTreeMap<u64, String>>, CodecError> {
    let mut scopes = BTreeMap::<Option<String>, BTreeMap<u64, String>>::new();
    let Some(namespace) = ir.native.namespace("f3d") else {
        return Ok(scopes);
    };
    let rows: Vec<ScopeRow> = namespace
        .arena_as_for_decode(ctx, "design_parameter_scopes")
        .map_err(CodecError::from)?;
    for row in rows {
        let member = crate::ids::member_key(&row.id).map(str::to_owned);
        scopes
            .entry(member)
            .or_default()
            .insert(row.record_index, row.id);
    }
    Ok(scopes)
}

/// The selection of the source elements `targets` of the document
/// `definition`, one native pick per element named by its record index in that
/// document, or `None` when the record lists none or lists one twice.
fn source_selection(targets: &[u64], definition: &ProductDefinitionId) -> Option<SetSelection> {
    let mut picks = Vec::with_capacity(targets.len());
    for target in targets {
        picks.push(Picked {
            target: PickTarget::Native { within: None },
            context: Some(PickContext::Definition(DefinitionRef {
                definition: definition.clone(),
                configuration: None,
            })),
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("f3d"),
                value: NativeNameValue::Integers(vec![i64::try_from(*target).ok()?]),
            }),
            domain: None,
            witness: None,
            resolved: None,
        });
    }
    if picks.is_empty() {
        return None;
    }
    Some(SetSelection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

/// Gives each stored feature of `features` whose native record is in `wanted`
/// a link to `definition`, with the body selection `source` where the derive
/// states one, and returns the native records it linked.
fn link_features(
    features: &mut [Feature],
    wanted: &[&String],
    definition: &ProductDefinitionId,
    source: Option<&SetSelection>,
) -> Vec<String> {
    let mut linked = Vec::new();
    for feature in features {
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
            source: source.cloned(),
            document: source.is_none().then(|| DefinitionRef {
                definition: definition.clone(),
                configuration: None,
            }),
            transform: None,
            scale: None,
            associative: Some(true),
            state: None,
            native_ref: Some(native_ref.clone()),
        }));
        linked.push(native_ref);
    }
    linked
}

/// Gives each followed source member that the merge did not read an external
/// definition, and links the stored feature of each derive scope to the
/// definition of its source member.
pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    followed: &Followed,
    losses: &mut Vec<LossNote>,
    notes: &mut Vec<String>,
) -> Result<(), CodecError> {
    if followed.documents.is_empty() {
        return Ok(());
    }
    let mut definitions = BTreeMap::new();
    for (path, document) in &followed.identities {
        if let Some((definition, _)) = followed.merged.get(path) {
            definitions.insert(path.clone(), definition.clone());
            continue;
        }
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
    for (from, derives) in &followed.documents {
        let member = if *from == followed.root {
            Some(None)
        } else {
            followed
                .merged
                .get(from)
                .map(|(_, scope)| Some(scope.clone()))
        };
        let rows = member.and_then(|member| scopes.get(&member));
        for (derive, to) in derives {
            let Some(definition) = definitions.get(to) else {
                continue;
            };
            let wanted = rows
                .map(|rows| {
                    derive
                        .scope_records
                        .iter()
                        .filter_map(|record| rows.get(record))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let selection = source_selection(&derive.body_targets, definition);
            let linked = link_features(
                &mut ir.design.features,
                &wanted,
                definition,
                selection.as_ref(),
            );
            for native_ref in &linked {
                losses.retain(|loss| {
                    loss.code != F3dLossCode::FeatureDerivedBaseUnresolved.kind()
                        || !loss.message.contains(native_ref.as_str())
                });
            }
            notes.push(format!(
                "derive record {} ({}) of {from} follows member {to} ({}): {} result entit(ies), {} source element(s), {} stored feature(s) linked, source {}",
                derive.record_index,
                derive.derived_name,
                derive.source_name,
                derive.result_count,
                derive.source_targets.len(),
                linked.len(),
                if followed.merged.contains_key(to) {
                    "merged"
                } else {
                    "external"
                }
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
