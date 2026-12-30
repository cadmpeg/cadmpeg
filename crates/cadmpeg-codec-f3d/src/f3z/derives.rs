// SPDX-License-Identifier: Apache-2.0
//! Follows the derive operations of the model root to the source documents
//! the archive packs
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::error::readable;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::{PickContext, Picks, SetSelection};
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ExternalDocument;

use super::F3zSession;
use crate::design::decode::external_derive::{
    decode_external_derives, DesignExternalDerive, EXTERNAL_DERIVE_TYPE,
};
use crate::design_v11::derived_context::{derived_origin, source_selection, LinkSource};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::xref::message_name;
use cadmpeg_f3d_native::records::feature::derived_base::is_derived_base_kind;

pub(super) mod single;

struct Document {
    asset_guid: Option<String>,
    derives: Vec<DesignExternalDerive>,
    sources: Vec<String>,
}

#[derive(Default)]
pub(super) struct Followed {
    root: String,
    documents: BTreeMap<String, Vec<(DesignExternalDerive, String)>>,
    identities: BTreeMap<String, ExternalDocument>,
    merged: BTreeMap<String, (ProductDefinitionId, String)>,
    pub(super) unread: NamedRecords,
}

impl Followed {
    pub(super) fn emit_unread(&self, losses: &mut Vec<LossNote>) {
        if !self.unread.is_empty() {
            losses.push(F3dLossCode::HistoryExternalDeriveLayoutAssumed.note_records(
                &self.unread,
                "registered ExternalDerived v4 record(s) do not match the expected frame layout and are omitted.",
            ));
        }
    }

    pub(super) fn member_paths(&self) -> Vec<String> {
        self.identities.keys().cloned().collect()
    }

    pub(super) fn record_merged(
        &mut self,
        path: &str,
        definition: ProductDefinitionId,
        scope: String,
    ) {
        self.merged.insert(path.to_owned(), (definition, scope));
    }
}

use cadmpeg_f3d_native::native::ScopeRow;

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
    unread: &mut NamedRecords,
) -> Result<Option<Document>, CodecError> {
    let read = session
        .archive
        .with_member_scan(&session.scan, path, |scan| {
            let derives = decode_external_derives(scan, unread)?;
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
    readable(read)
}

fn unique_path<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut paths = paths.into_iter();
    let path = paths.next()?;
    paths.all(|other| other == path).then_some(path)
}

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

fn locate(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    cache: &mut BTreeMap<String, Option<Document>>,
    candidates: &[String],
    guid: &str,
    unread: &mut NamedRecords,
) -> Result<Option<String>, CodecError> {
    let mut matching = Vec::new();
    for path in candidates {
        if !cache.contains_key(path) {
            let document = read_document(ctx, session, path, unread)?;
            cache.insert(path.clone(), document);
        }
        let matches = cache
            .get(path)
            .and_then(Option::as_ref)
            .and_then(|document| document.asset_guid.as_deref())
            .is_some_and(|asset| asset.eq_ignore_ascii_case(guid));
        if matches {
            matching.push(path.as_str());
        }
    }
    Ok(unique_path(matching).map(str::to_owned))
}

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
    let document = read_document(ctx, session, &root, &mut followed.unread)?;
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
                &mut followed.unread,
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

fn scope_ids(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<Option<String>, BTreeMap<u64, ScopeRow>>, CodecError> {
    let mut scopes = BTreeMap::<Option<String>, BTreeMap<u64, ScopeRow>>::new();
    let Some(namespace) = ir.native.own(token) else {
        return Ok(scopes);
    };
    let rows =
        cadmpeg_f3d_native::native::load_scope_rows(ctx, namespace).map_err(CodecError::from)?;
    for row in rows {
        let member = cadmpeg_f3d_native::ids::member_key(&row.id).map(str::to_owned);
        scopes
            .entry(member)
            .or_default()
            .insert(row.record_index, row);
    }
    Ok(scopes)
}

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
                    .and_then(cadmpeg_f3d_native::ids::member_key)
                    == Some(scope)
        });
        if let (Some(sketch), None) = (matching.next(), matching.next()) {
            found.push(sketch.id.clone());
        }
    }
    found
}

fn is_derive_timeline_item(feature: &Feature, record_index: u32) -> bool {
    let suffix = format!(":{record_index}");
    feature.id.as_str().ends_with(&suffix)
        && matches!(
            &feature.definition.operation,
            FeatureOperation::Native { kind, .. }
                if kind.as_str().strip_prefix("f3d:").is_some_and(|name| {
                    name.eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)
                })
        )
}

fn link_timeline_item(feature: &mut Feature, record_index: u32, source: &SetSelection) -> bool {
    if !is_derive_timeline_item(feature, record_index) {
        return false;
    }
    let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = &feature.definition.operation
    else {
        return false;
    };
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
    true
}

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

fn timeline_item(features: &[Feature], member: Option<&str>, record_index: u32) -> Option<usize> {
    features.iter().position(|feature| {
        let own = feature
            .native_ref
            .as_ref()
            .and_then(|native| cadmpeg_f3d_native::ids::member_key(native.as_str()));
        own == member && is_derive_timeline_item(feature, record_index)
    })
}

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

pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    followed: &Followed,
    losses: &mut Vec<LossNote>,
    notes: &mut Vec<String>,
) -> Result<BTreeSet<ProductDefinitionId>, CodecError> {
    followed.emit_unread(losses);
    if followed.documents.is_empty() {
        return Ok(BTreeSet::new());
    }
    let held: BTreeSet<_> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect();
    let merged_defs: BTreeSet<_> = followed
        .merged
        .values()
        .map(|(definition, _)| definition.clone())
        .collect();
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
                    if link_timeline_item(item, derive.record_index, selection) {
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
                let Some(feature_id) = ir
                    .design
                    .features
                    .iter()
                    .find(|feature| {
                        feature.native_ref.as_ref().map(Identity::as_str)
                            == Some(native_ref.as_str())
                    })
                    .map(|feature| feature.id.clone())
                else {
                    continue;
                };
                crate::design_v11::rewrite_omitted_operands(losses, &feature_id, |operand| {
                    match operand {
                        "the source of the derived bodies" => None,
                        "the source and the frame of the derived bodies" => {
                            Some("the frame of the derived bodies")
                        }
                        other => Some(other),
                    }
                });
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
                "derive record {} ({:?}) of {from_name} follows member {to_name} ({:?}): {} result entit(ies), {} source element(s), {} stored feature(s) linked, source {}",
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
    let linked = linked_definitions(&ir.design.features);
    ir.model.product_definitions.retain(|definition| {
        held.contains(&definition.id)
            || merged_defs.contains(&definition.id)
            || linked.contains(&definition.id)
    });
    Ok(linked)
}

#[cfg(test)]
mod tests;
