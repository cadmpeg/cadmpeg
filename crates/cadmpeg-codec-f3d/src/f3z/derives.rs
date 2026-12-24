// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of the model root to the source documents
//! the archive packs
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickContext, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use serde::Deserialize;

use super::F3zSession;
use crate::design::decode::external_derive::{
    decode_external_derives, DesignExternalDerive, EXTERNAL_DERIVE_TYPE,
};
use crate::loss::F3dLossCode;
use crate::records::feature::derived_base::is_derived_base_kind;
use crate::records::identity::Located;
use crate::xref::message_name;

pub(super) mod single;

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

cadmpeg_core::named_optional_field!(deserialize_label, Located<String>, "label");

/// A scope row of the Design stream, as far as the join reads it.
#[derive(Deserialize)]
struct ScopeRow {
    id: String,
    record_index: u64,
    #[serde(default)]
    kind: String,
    /// The custom label that the scope tail stores.
    #[serde(default, deserialize_with = "deserialize_label")]
    label: Option<Located<String>>,
}

/// The name of the timeline item of `derive`, whose derived base scopes are
/// `scopes`: the first custom label of a scope, else the name that the derive
/// record stores.
fn item_name<'a>(derive: &'a DesignExternalDerive, scopes: &[&'a ScopeRow]) -> Option<&'a str> {
    scopes
        .iter()
        .filter_map(|row| row.label.as_ref())
        .map(|label| label.value.as_str())
        .chain([derive.derived_name.as_str()])
        .find(|name| !name.trim().is_empty())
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

/// The scope rows of the Design streams by the placement scope of their
/// member (`None` for the root) and record index.
fn scope_ids(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<Option<String>, BTreeMap<u64, ScopeRow>>, CodecError> {
    let mut scopes = BTreeMap::<Option<String>, BTreeMap<u64, ScopeRow>>::new();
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
            .insert(row.record_index, row);
    }
    Ok(scopes)
}

/// The selection of the source elements of the document `definition`: one
/// native pick for each body record index in `bodies`, named by its record
/// index in that document, and one sketch pick for each sketch of `sketches`.
/// A source element that the derive names twice is picked once. `None` when
/// the derive names none.
fn source_selection(
    bodies: &[u64],
    sketches: &[SketchId],
    definition: &ProductDefinitionId,
) -> Option<SetSelection> {
    let context = || {
        Some(PickContext::Definition(DefinitionRef {
            definition: definition.clone(),
            configuration: None,
        }))
    };
    let mut picks = Vec::with_capacity(bodies.len() + sketches.len());
    let mut seen_bodies = Vec::new();
    for target in bodies {
        if seen_bodies.contains(target) {
            continue;
        }
        seen_bodies.push(*target);
        picks.push(Picked {
            target: PickTarget::Native { within: None },
            context: context(),
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("f3d"),
                value: NativeNameValue::Integers(vec![i64::try_from(*target).ok()?]),
            }),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        });
    }
    let mut seen_sketches = Vec::new();
    for sketch in sketches {
        if seen_sketches.contains(&sketch) {
            continue;
        }
        seen_sketches.push(sketch);
        picks.push(Picked {
            target: PickTarget::Sketch(sketch.clone()),
            context: context(),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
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
            origin: StoredOrigin::Linked(Box::new(Link {
                source: Some(source.clone()),
                document: None,
                transform: None,
                scale: None,
                associative: Some(true),
                state: None,
                native_ref: feature.native_ref.clone(),
            })),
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
        linked.push(native_ref.as_str().to_owned());
    }
    linked
}

/// The position in `features` of the native timeline item of the derive record
/// `record_index` of the document with the placement scope `member` (`None` for
/// the root).
fn timeline_item(features: &[Feature], member: Option<&str>, record_index: u32) -> Option<usize> {
    let suffix = format!(":{record_index}");
    features.iter().position(|feature| {
        let own = feature
            .native_ref
            .as_ref()
            .and_then(|native| crate::ids::member_key(native.as_str()));
        own == member
            && feature.id.as_str().ends_with(&suffix)
            && matches!(
                &feature.definition.operation,
                FeatureOperation::Native { kind, .. }
                    if kind.as_str().strip_prefix("f3d:").is_some_and(|name| {
                        name.eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)
                    })
            )
    })
}

/// The position in `features` of the one feature whose native record is in
/// `scopes`; `None` where none or several are.
fn scope_feature(features: &[Feature], scopes: &[&str]) -> Option<usize> {
    let mut found = features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            feature
                .native_ref
                .as_ref()
                .is_some_and(|native| scopes.contains(&native.as_str()))
        })
        .map(|(at, _)| at);
    let at = found.next()?;
    found.next().is_none().then_some(at)
}

/// The number of source elements of `derive` that are neither a body nor a
/// sketch, which its link does not state.
fn other_elements(derive: &DesignExternalDerive) -> usize {
    derive
        .source_targets
        .iter()
        .filter(|target| {
            !derive.body_targets.contains(target) && !derive.sketch_targets.contains(target)
        })
        .collect::<BTreeSet<_>>()
        .len()
}

/// Gives each followed source member that the merge did not read an external
/// definition, and links the stored feature of each derive scope to the
/// definition of its source member. The timeline item of a derive takes the
/// custom label of its scope, else the name that the derive record stores.
pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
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
            let mut definition =
                ProductDefinition::new(id.clone(), Storage::External(document.clone()));
            definition.label = followed
                .documents
                .values()
                .flatten()
                .find(|(derive, to)| to == path && !derive.source_name.trim().is_empty())
                .map(|(derive, _)| derive.source_name.clone());
            ir.model.product_definitions.push(definition);
        }
        definitions.insert(path.clone(), id);
    }
    let scopes = scope_ids(ctx, token, ir)?;
    for (from, derives) in &followed.documents {
        let member = if *from == followed.root {
            Some(None)
        } else {
            followed
                .merged
                .get(from)
                .map(|(_, scope)| Some(scope.clone()))
        };
        let rows = member.as_ref().and_then(|member| scopes.get(member));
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
            let item = member.as_ref().and_then(|member| {
                timeline_item(&ir.design.features, member.as_deref(), derive.record_index)
            });
            let bases = wanted
                .iter()
                .copied()
                .filter(|row| is_derived_base_kind(&row.kind))
                .collect::<Vec<_>>();
            let named = item.or_else(|| {
                let ids = bases.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
                scope_feature(&ir.design.features, &ids)
            });
            if let (Some(feature), Some(name)) = (
                named.and_then(|at| ir.design.features.get_mut(at)),
                item_name(derive, &bases),
            ) {
                feature.name = Some(name.to_owned());
            }
            // The link names a sketch that the merge did not read by its record
            // index, as it names a body.
            let source_scope = followed.merged.get(to).map(|(_, scope)| scope.as_str());
            let mut targets = derive.body_targets.clone();
            let mut sketches = Vec::new();
            for target in &derive.sketch_targets {
                let read = source_scope.and_then(|scope| {
                    merged_sketches(ir, scope, std::slice::from_ref(target)).pop()
                });
                match read {
                    Some(sketch) => sketches.push(sketch),
                    None => targets.push(*target),
                }
            }
            let selection = source_selection(&targets, &sketches, definition);
            let wanted = wanted.iter().map(|row| &row.id).collect::<Vec<_>>();
            let mut linked = link_features(
                &mut ir.design.features,
                &wanted,
                definition,
                selection.as_ref(),
            );
            if linked.is_empty() {
                let item = item.and_then(|at| ir.design.features.get_mut(at));
                if let (Some(selection), Some(item)) = (selection.as_ref(), item) {
                    if link_timeline_item(
                        std::slice::from_mut(item),
                        derive.record_index,
                        selection,
                    ) {
                        linked.push(format!(
                            "timeline item of derive record {}",
                            derive.record_index
                        ));
                        if !derive.body_targets.is_empty() {
                            losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                                "derive record {}: its timeline item links the source and does not state the derived bodies.",
                                derive.record_index
                            )));
                        }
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
            let others = other_elements(derive);
            if others > 0 && !linked.is_empty() {
                losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                    "derive record {}: the link does not state {others} source element(s) that are neither a body nor a sketch.",
                    derive.record_index
                )));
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
    Ok(())
}

#[cfg(test)]
mod tests;
