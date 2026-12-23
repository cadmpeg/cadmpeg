// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of the model root to the source documents
//! the archive packs
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use serde::Deserialize;

use super::F3zSession;
use crate::design::decode::external_derive::{
    decode_external_derives, DesignExternalDerive, EXTERNAL_DERIVE_TYPE,
};
use crate::design_v11::derived_context::{
    definition_id, derived_origin, source_selection, unite, LinkSource,
};
use crate::loss::F3dLossCode;
use crate::records::feature::derived_context::DesignDerivedContext;
use crate::xref::message_name;

/// The derive records of one archive member, in both forms, and the members
/// its Redirections table lists as derived sources and as external components.
struct Document {
    asset_guid: Option<String>,
    derives: Vec<DesignExternalDerive>,
    contexts: Vec<DesignDerivedContext>,
    sources: Vec<String>,
    placed: Vec<String>,
}

/// The derive records of the model root and of the members it reaches, with
/// the archive member each names.
#[derive(Default)]
pub(super) struct Followed {
    /// The model root's member path.
    root: String,
    /// The derive records of each member that holds one, with the target
    /// member of each, by member path.
    documents: BTreeMap<String, Vec<(DesignExternalDerive, String)>>,
    /// The source member of each `DerivedContext` record, by the external
    /// definition of the document that it names.
    contexts: BTreeMap<ProductDefinitionId, Source>,
    /// The members with the stored asset GUID of a `DerivedContext` record and
    /// another version, by the definition of the document that it names.
    passed: BTreeMap<ProductDefinitionId, BTreeSet<String>>,
    /// The identity of each followed source member.
    identities: BTreeMap<String, ExternalDocument>,
    /// The definition and placement scope of each source member that the
    /// merge read.
    merged: BTreeMap<String, (ProductDefinitionId, String)>,
}

/// The archive member that holds the document of a `DerivedContext` record.
struct Source {
    path: String,
    /// What the reading rests on, where it is not the one member with the
    /// stored version URN and no other asset GUID.
    assumed: Option<String>,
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

    /// Records the member of a record that names `document`. A member that the
    /// stored version settles goes before another one.
    fn join(&mut self, document: ProductDefinitionId, source: Source) {
        match self.contexts.entry(document) {
            Entry::Vacant(vacant) => {
                vacant.insert(source);
            }
            Entry::Occupied(mut held) if held.get().path != source.path => {
                let held = held.get_mut();
                if held.assumed.is_some() && source.assumed.is_none() {
                    *held = source;
                }
                held.assumed =
                    Some("the tables of the deriving documents list different members".to_owned());
            }
            Entry::Occupied(_) => {}
        }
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
            let (sources, placed): (Vec<_>, _) =
                match crate::xref::decode(ctx, scan, &mut Vec::new()) {
                    Ok(Some(table)) => (
                        table
                            .derived_references
                            .iter()
                            .map(|row| row.relative_path.as_str().to_owned())
                            .collect(),
                        table
                            .references
                            .iter()
                            .map(|row| row.relative_path.as_str().to_owned())
                            .collect(),
                    ),
                    Ok(None) => (Vec::new(), Vec::new()),
                    Err(failure) => return Err(failure.error),
                };
            // A derive reaches only the members that the table lists as sources.
            let (derives, contexts) = if sources.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                (
                    decode_external_derives(scan)?,
                    crate::design::decode::derived_context::decode(ctx, scan)?,
                )
            };
            Ok(Document {
                asset_guid: scan.design_asset_guid().map(str::to_owned),
                derives,
                contexts,
                sources,
                placed,
            })
        });
    match read {
        Ok(document) => Ok(Some(document)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// The document at `path`, read once. `None` where the archive does not hold
/// it or it is unreadable.
fn document<'c>(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    cache: &'c mut BTreeMap<String, Option<Document>>,
    path: &str,
) -> Result<Option<&'c Document>, CodecError> {
    if !cache.contains_key(path) {
        let document = read_document(ctx, session, path)?;
        cache.insert(path.to_owned(), document);
    }
    Ok(cache.get(path).and_then(Option::as_ref))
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
        let asset = document(ctx, session, cache, path)?
            .and_then(|document| document.asset_guid.as_deref());
        if asset.is_some_and(|asset| asset.eq_ignore_ascii_case(guid)) {
            return Ok(Some(path.clone()));
        }
    }
    Ok(None)
}

/// Whether the version URN `stated` of a member is that of another version
/// than `context` stores: its version URN, or else the version number at the
/// end of the document name.
fn is_another_version(context: &DesignDerivedContext, stated: &str) -> bool {
    if let Some(version) = &context.source_version_urn {
        return version != stated;
    }
    let number = |text: &str, before| {
        let (_, number) = text.rsplit_once::<&str>(before)?;
        number.parse::<u64>().ok()
    };
    number(&context.source_name, " v")
        .zip(number(stated, "?version="))
        .is_some_and(|(stored, stated)| stored != stated)
}

/// The members among `sources` that hold the document of `context`, and those
/// that it passes over: the members for which the design description states its
/// version URN, or else those with the Design asset GUID that it stores, of
/// which the ones of another version are passed over.
fn context_source(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    cache: &mut BTreeMap<String, Option<Document>>,
    sources: &[String],
    context: &DesignDerivedContext,
) -> Result<(Option<Source>, Vec<String>), CodecError> {
    let version = context.source_version_urn.as_deref();
    let stated = |path: &str| {
        let identity = session.document_identity(path)?;
        identity.version.as_ref().map(NonBlankString::as_str)
    };
    let mut sources = sources.to_vec();
    sources.sort_unstable();
    sources.dedup();
    let mut same = Vec::new();
    let mut other = Vec::new();
    for path in &sources {
        let asset = document(ctx, session, cache, path)?
            .and_then(|document| document.asset_guid.as_deref())
            .zip(context.source_asset.as_deref())
            .map(|(asset, stored)| asset.eq_ignore_ascii_case(stored));
        same.push((path, asset));
    }
    let versioned = |path: &str| version.is_some() && stated(path) == version;
    let by_version = same.iter().any(|(path, _)| versioned(path));
    same.retain(|(path, asset)| {
        if by_version {
            return versioned(path);
        }
        if *asset != Some(true) {
            return false;
        }
        let another = stated(path).is_some_and(|stated| is_another_version(context, stated));
        if another {
            other.push((*path).clone());
        }
        !another
    });
    let Some((path, asset)) = same
        .iter()
        .find(|(_, asset)| *asset == Some(true))
        .or(same.first())
    else {
        return Ok((None, other));
    };
    let assumed = match (by_version, same.len(), *asset != Some(false)) {
        (true, 1, true) => None,
        (true, 1, false) => Some("it has the stored version and another asset GUID".to_owned()),
        (true, count, _) => Some(format!("{count} members have the stored version")),
        (false, 1, _) => Some("it has the stored asset GUID".to_owned()),
        (false, count, _) => Some(format!("{count} members have the stored asset GUID")),
    };
    let path = (*path).clone();
    Ok((Some(Source { path, assumed }), other))
}

/// Resolves each derive record of the model root, and of each member it
/// reaches through derives, to the archive member that holds its source
/// document, and the `DerivedContext` records of the members that it places.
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
    // Each member, and whether derives reach it.
    let mut visited = BTreeSet::from([(root.clone(), true)]);
    let mut pending = vec![(root, true)];
    while let Some((from, derived)) = pending.pop() {
        let Some(document) = document(ctx, session, &mut cache, &from)? else {
            continue;
        };
        let derives = if derived {
            document.derives.clone()
        } else {
            Vec::new()
        };
        let contexts = document.contexts.clone();
        let sources = document.sources.clone();
        for to in &document.placed {
            if visited.insert((to.clone(), false)) {
                pending.push((to.clone(), false));
            }
        }
        let mut targets = Vec::new();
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
            targets.push(to);
        }
        for context in contexts {
            let document = definition_id(&context);
            let (source, passed) = context_source(ctx, session, &mut cache, &sources, &context)?;
            if !passed.is_empty() {
                followed
                    .passed
                    .entry(document.clone())
                    .or_default()
                    .extend(passed);
            }
            if let Some(source) = source {
                targets.push(source.path.clone());
                followed.join(document, source);
            }
        }
        for to in targets {
            if visited.insert((to.clone(), true)) {
                let identity = session.document_identity(&to).cloned().unwrap_or_default();
                followed.identities.insert(
                    to.clone(),
                    ExternalDocument {
                        path: NonBlankString::new(to.as_str()),
                        ..identity
                    },
                );
                pending.push((to, true));
            }
        }
    }
    Ok(followed)
}

/// The derive scopes of the Design streams by the placement scope of their
/// member (`None` for the root) and record index.
fn scope_ids(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<Option<String>, BTreeMap<u64, String>>, CodecError> {
    let mut scopes = BTreeMap::<Option<String>, BTreeMap<u64, String>>::new();
    let Some(namespace) = ir.native.own(token) else {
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

/// The sketches that the merge read from the member scope `scope` and that
/// the records `targets` of that member name.
fn merged_sketches(ir: &cadmpeg_ir::CadIr, scope: &str, targets: &[u64]) -> Vec<SketchId> {
    let mut found = Vec::new();
    for target in targets {
        let suffix = format!("@{target}");
        let mut matching = ir.design.sketches.iter().filter(|sketch| {
            sketch.id.as_str().ends_with(&suffix)
                && sketch
                    .native_ref
                    .as_ref()
                    .map(Identity::as_str)
                    .and_then(crate::ids::member_key)
                    == Some(scope)
        });
        if let (Some(sketch), None) = (matching.next(), matching.next()) {
            found.push(sketch.id.clone());
        }
    }
    found
}

/// Gives the native timeline item of the derive record `record_index` the
/// stored operation of a derive link, and returns whether it did.
fn link_timeline_item(features: &mut [Feature], record_index: u32, source: &SetSelection) -> bool {
    let suffix = format!(":{record_index}");
    for feature in features {
        if !feature.id.as_str().ends_with(&suffix) {
            continue;
        }
        let FeatureOperation::Native {
            kind,
            native_options,
            source_settings,
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        if !kind
            .as_str()
            .strip_prefix("f3d:")
            .is_some_and(|name| name.eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE))
        {
            continue;
        }
        feature.definition.operation = FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: derived_origin(
                LinkSource::Elements(source.clone()),
                Some(true),
                feature.native_ref.clone(),
            ),
            native_options: native_options.clone(),
            source_settings: source_settings.clone(),
        };
        return true;
    }
    false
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
        if !wanted
            .iter()
            .any(|scope| scope.as_str() == native_ref.as_str())
        {
            continue;
        }
        let FeatureOperation::Stored { origin, .. } = &mut feature.definition.operation else {
            continue;
        };
        if !matches!(origin, StoredOrigin::Base {}) {
            continue;
        }
        let named = source.cloned().map_or_else(
            || LinkSource::Document(definition.clone()),
            LinkSource::Elements,
        );
        *origin = derived_origin(named, Some(true), Some(native_ref.clone()));
        linked.push(native_ref.as_str().to_owned());
    }
    linked
}

/// Gives each followed source member that the merge did not read an external
/// definition, and links the stored feature of each derive scope and of each
/// `DerivedContext` record to the definition of its source member.
pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    followed: &Followed,
    losses: &mut Vec<LossNote>,
    notes: &mut Vec<String>,
) -> Result<(), CodecError> {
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
    let scopes = if followed.documents.is_empty() {
        BTreeMap::new()
    } else {
        scope_ids(ctx, token, ir)?
    };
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
            let sketches = followed
                .merged
                .get(to)
                .map(|(_, scope)| merged_sketches(ir, scope, &derive.sketch_targets))
                .unwrap_or_default();
            let selection = source_selection(&derive.body_targets, &sketches, definition);
            let mut linked = link_features(
                &mut ir.design.features,
                &wanted,
                definition,
                selection.as_ref(),
            );
            if linked.is_empty() {
                if let Some(selection) = selection.as_ref() {
                    if link_timeline_item(&mut ir.design.features, derive.record_index, selection) {
                        linked.push(format!(
                            "timeline item of derive record {}",
                            derive.record_index
                        ));
                    }
                }
            }
            for native_ref in &linked {
                let feature = ir.design.features.iter().find(|feature| {
                    feature.native_ref.as_ref().map(Identity::as_str) == Some(native_ref.as_str())
                });
                let prefix = feature.map(|feature| format!("feature {}:", feature.id));
                *losses = losses
                    .drain(..)
                    .filter_map(|loss| {
                        if loss.code != F3dLossCode::FeatureDesignOperandOmitted.kind() {
                            return Some(loss);
                        }
                        if prefix
                            .as_ref()
                            .is_some_and(|prefix| loss.message.starts_with(prefix))
                        {
                            if loss.message.ends_with("the source of the derived bodies.") {
                                return None;
                            }
                            if loss
                                .message
                                .contains("the source and the frame of the derived bodies")
                            {
                                return Some(F3dLossCode::FeatureDesignOperandOmitted.note(
                                    loss.message.replace(
                                        "the source and the frame of the derived bodies",
                                        "the frame of the derived bodies",
                                    ),
                                ));
                            }
                        }
                        (!loss.message.contains(native_ref.as_str())).then_some(loss)
                    })
                    .collect();
            }
            let known = followed
                .identities
                .keys()
                .map(String::as_str)
                .chain([followed.root.as_str()]);
            let from_name = message_name(from, known.clone());
            let to_name = message_name(to, known);
            notes.push(format!(
                "derive record {} ({}) of {from_name} follows member {to_name} ({}): {} result entit(ies), {} source element(s), {} stored feature(s) linked, source {}",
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
    let known = || {
        let followed_paths = followed.identities.keys();
        let passed = followed.passed.values().flatten();
        followed_paths
            .chain(passed)
            .map(String::as_str)
            .chain([followed.root.as_str()])
    };
    let names = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, definition.source_name.as_deref()?)))
        .collect::<BTreeMap<_, _>>();
    let mut members = BTreeMap::new();
    for (document, source) in &followed.contexts {
        let (Some(member), Some(name)) = (definitions.get(&source.path), names.get(document))
        else {
            continue;
        };
        if let Some(assumed) = &source.assumed {
            losses.push(F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
                "the archive member {} is read as the document `{name}` that a derive record names: {assumed} (DR-4509).",
                message_name(&source.path, known())
            )));
        }
        members.insert(document.clone(), member.clone());
    }
    for (document, passed) in &followed.passed {
        let Some(name) = names.get(document) else {
            continue;
        };
        for path in passed {
            losses.push(F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
                "the archive member {} is not read as the document `{name}` that a derive record names: it has the stored asset GUID and another version (DR-4509).",
                message_name(path, known())
            )));
        }
    }
    unite(ir, &members, losses)
}

#[cfg(test)]
mod tests;
