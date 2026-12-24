// SPDX-License-Identifier: Apache-2.0
//! Definition keys of archive members
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).
//!
//! The merge qualifies the records of each member by the scope of the
//! placement it reads the member at. This pass gives each member the key
//! that its archive path states, so that the key of a member does not
//! change with the order or the number of its placements.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::{EntityRewrite, Model};
use cadmpeg_ir::ids::{IdentityKey, ProductDefinitionId, UnknownId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, TextReplacements};
use cadmpeg_ir::{SourceFidelity, StreamName};

use super::merge::InstanceScopes;
use crate::ids::{
    member_definition_id, member_definition_key, member_key, MEMBER_DEFINITION_SCOPE, SCHEME_PREFIX,
};
use crate::records::feature::scope_joint::ScopeJoint;

/// The definition key of each placement scope of a member read from a file.
pub(super) struct MemberKeys {
    keys: HashMap<String, String, FastBuildHasher>,
    /// The scopes the merge read a member at.
    read: HashSet<String, FastBuildHasher>,
    /// The key of the member whose record each member's `File` definition
    /// is, by the scope the member was read at; `None` for the root file.
    placers: HashMap<String, Option<String>, FastBuildHasher>,
}

impl MemberKeys {
    /// Reads the members from the merged model, before `own_once` renames
    /// the placing occurrences that `instance_scopes` keys.
    pub(super) fn new(model: &Model, instance_scopes: &InstanceScopes) -> Self {
        let definitions = model
            .product_definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect::<HashMap<_, _>>();
        let prototypes = model
            .occurrences
            .iter()
            .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
            .collect::<HashMap<_, _>>();
        let mut keys = HashMap::default();
        let mut read = HashSet::default();
        let mut placing_scopes = HashMap::<String, Vec<Option<&str>>>::new();
        for (placing, scope) in instance_scopes {
            let Some(scope) = scope.strip_prefix(SCHEME_PREFIX) else {
                continue;
            };
            let Some(definition) = prototypes
                .get(placing.as_str())
                .and_then(|prototype| definitions.get(prototype))
            else {
                continue;
            };
            let Storage::File {
                document,
                source: Some(_),
            } = &definition.storage
            else {
                continue;
            };
            let (Some(path), Some(read_at)) = (
                &document.path,
                member_definition_key(definition.id.as_str()),
            ) else {
                continue;
            };
            let key = IdentityKey::encode_segment(path.as_str())
                .as_str()
                .to_owned();
            keys.insert(scope.to_owned(), key.clone());
            keys.insert(read_at.to_owned(), key);
            read.insert(read_at.to_owned());
            placing_scopes
                .entry(read_at.to_owned())
                .or_default()
                .push(member_key(placing.as_str()));
        }
        // The root file places a member before any member does; among
        // members, the one with the least key places it.
        let placers = placing_scopes
            .into_iter()
            .filter_map(|(read_at, scopes)| {
                let mut placers = scopes
                    .into_iter()
                    .map(|scope| match scope {
                        None => Some(None),
                        Some(scope) => keys.get(scope).cloned().map(Some),
                    })
                    .collect::<Option<Vec<_>>>()?;
                placers.sort_unstable();
                Some((read_at, placers.into_iter().next()?))
            })
            .collect();
        Self {
            keys,
            read,
            placers,
        }
    }

    /// `id` with the key of the member it was read from in place of the
    /// placement scope that qualifies it. A member's `File` definition takes
    /// the member's key, and the key of the member that places it as its
    /// qualifier.
    pub(super) fn map(&self, id: &str) -> Option<String> {
        if let Some(read_at) = member_definition_key(id) {
            let key = self.keys.get(read_at)?;
            let placer = self.placers.get(read_at)?;
            return member_definition_id(placer.as_deref(), key)
                .ok()
                .map(|id| id.as_str().to_owned());
        }
        let scope = member_key(id)?;
        let key = self.keys.get(scope)?;
        let alone = &id[SCHEME_PREFIX.len() + scope.len() + 1..];
        Some(format!("{SCHEME_PREFIX}{key}@{alone}"))
    }

    /// The identity prefix of a member, whose records [`Self::map`] renames.
    pub(super) fn map_prefix(&self, prefix: &str) -> Option<String> {
        let key = self.keys.get(prefix.strip_suffix('@')?)?;
        Some(format!("{key}@"))
    }

    /// `text` with each id read from a member, and each member's `File`
    /// definition id, as [`Self::map`] states it.
    fn rekey_text(&self, text: &str) -> Option<String> {
        let definition = MEMBER_DEFINITION_SCOPE;
        let mut out = String::new();
        let mut last = 0;
        for (at, _) in text.match_indices(SCHEME_PREFIX) {
            if at < last {
                continue;
            }
            let start = at + SCHEME_PREFIX.len();
            let rest = &text[start..];
            let end = rest
                .find(|c: char| c == '@' || c == ':' || c.is_whitespace())
                .unwrap_or(rest.len());
            let local = rest[end..].strip_prefix('@').unwrap_or(rest);
            // A `File` definition id ends with the scope its member was read
            // at: the longest such scope the text continues with.
            let read_at = local.strip_prefix(definition).and_then(|tail| {
                self.read
                    .iter()
                    .filter(|scope| tail.starts_with(scope.as_str()))
                    .max_by_key(|scope| scope.len())
            });
            let (span, target) = match read_at {
                Some(read_at) => {
                    let span = rest.len() - local.len() + definition.len() + read_at.len();
                    let target = self
                        .map(&text[at..start + span])
                        .and_then(|id| id.strip_prefix(SCHEME_PREFIX).map(str::to_owned));
                    (span, target)
                }
                None if rest[end..].starts_with('@') => (end, self.keys.get(&rest[..end]).cloned()),
                None => continue,
            };
            let Some(target) = target else {
                continue;
            };
            out.push_str(&text[last..start]);
            out.push_str(&target);
            last = start + span;
        }
        (last != 0).then(|| {
            out.push_str(&text[last..]);
            out
        })
    }

    /// Gives every record read from a member and every `File` definition of
    /// a member its key, also where a loss names the record.
    ///
    /// An occurrence that a later placement of a member holds and whose id
    /// the member's own records already state takes the key suffix
    /// `/instance-<n>`.
    pub(super) fn apply(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut cadmpeg_ir::CadIr,
        joints: &mut Vec<ScopeJoint>,
        fidelity: &mut SourceFidelity,
        losses: &mut [LossNote],
    ) -> Result<(), CodecError> {
        if self.keys.is_empty() {
            return Ok(());
        }
        for loss in losses.iter_mut() {
            if let Some(message) = self.rekey_text(&loss.message) {
                loss.message = message;
            }
            cadmpeg_ir::unknown::part::map_give_up(loss, |id| {
                Ok(self.rekey_text(id).unwrap_or_else(|| id.to_owned()))
            })?;
        }
        let mut taken = HashSet::<String, FastBuildHasher>::default();
        let mut mapped = Vec::new();
        for occurrence in &ir.model.occurrences {
            let id = occurrence.id.as_str();
            match self.map(id) {
                Some(target) => {
                    let later = member_key(id).is_none_or(|scope| !self.read.contains(scope));
                    mapped.push((later, id, target));
                }
                None => {
                    taken.insert(id.to_owned());
                }
            }
        }
        mapped.sort_unstable();
        let mut occurrences =
            HashMap::with_capacity_and_hasher(mapped.len(), FastBuildHasher::default());
        for (_, id, target) in mapped {
            let mut free = target.clone();
            let mut instance = 0usize;
            while !taken.insert(free.clone()) {
                instance += 1;
                free = format!("{target}/instance-{instance}");
            }
            occurrences.insert(id.to_owned(), free);
        }
        let map = |id: &str| occurrences.get(id).cloned().or_else(|| self.map(id));

        let mut native_targets = BTreeMap::new();
        if ir.native.own(token).is_some() {
            let namespace = ir.native.own_mut(token);
            let workers = cadmpeg_core::parallelism();
            let mut arena_entries: Vec<(String, Vec<cadmpeg_ir::NativeRecord>)> = namespace
                .arenas_mut()
                .iter_mut()
                .filter(|(_, records)| !records.is_empty())
                .map(|(arena, records)| (arena.as_str().to_owned(), std::mem::take(records)))
                .collect();
            let total: usize = arena_entries.iter().map(|(_, records)| records.len()).sum();
            if workers > 1 && total >= 16 {
                struct NativeChunk {
                    arena_pos: usize,
                    start: usize,
                    end: usize,
                }
                let chunk_size = (total / workers).clamp(16, 128);
                let mut chunks = Vec::new();
                for (arena_pos, (_, records)) in arena_entries.iter().enumerate() {
                    let mut start = 0;
                    while start < records.len() {
                        let end = (start + chunk_size).min(records.len());
                        chunks.push(NativeChunk {
                            arena_pos,
                            start,
                            end,
                        });
                        start = end;
                    }
                }
                let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
                    let (ref arena_name, ref records) = arena_entries[chunk.arena_pos];
                    let mut rescoped = Vec::with_capacity(chunk.end - chunk.start);
                    let mut targets = Vec::new();
                    for record in &records[chunk.start..chunk.end] {
                        if let Some(target) = map(record.id()) {
                            targets.push((record.id().to_owned(), target));
                            let next = super::merge::rescope_record(
                                local,
                                record,
                                arena_name.as_str(),
                                &map,
                            )
                            .ok()?;
                            rescoped.push(next);
                        } else {
                            rescoped.push(record.clone());
                        }
                    }
                    Some((rescoped, targets))
                });
                let mut out_arenas: Vec<Vec<cadmpeg_ir::NativeRecord>> = arena_entries
                    .iter()
                    .map(|(_, records)| Vec::with_capacity(records.len()))
                    .collect();
                let mut committed = 0usize;
                for (chunk, fork) in chunks.iter().zip(forks) {
                    if !ctx.commit_fork(&fork) {
                        break;
                    }
                    let (rescoped, targets) = fork.value;
                    native_targets.extend(targets);
                    out_arenas[chunk.arena_pos].extend(rescoped);
                    committed += 1;
                }
                for chunk in &chunks[committed..] {
                    let (ref arena_name, ref records) = arena_entries[chunk.arena_pos];
                    for record in &records[chunk.start..chunk.end] {
                        if let Some(target) = map(record.id()) {
                            native_targets.insert(record.id().to_owned(), target);
                            out_arenas[chunk.arena_pos].push(super::merge::rescope_record(
                                ctx,
                                record,
                                arena_name.as_str(),
                                &map,
                            )?);
                        } else {
                            out_arenas[chunk.arena_pos].push(record.clone());
                        }
                    }
                }
                for ((arena_name, _), rescoped) in arena_entries.into_iter().zip(out_arenas) {
                    if let Some(slot) = namespace
                        .arenas_mut()
                        .iter_mut()
                        .find(|(k, _)| k.as_str() == arena_name)
                        .map(|(_, v)| v)
                    {
                        *slot = rescoped;
                    }
                }
            } else {
                for (arena_name, mut records) in arena_entries.drain(..) {
                    for record in &mut records {
                        let Some(target) = map(record.id()) else {
                            continue;
                        };
                        native_targets.insert(record.id().to_owned(), target);
                        *record =
                            super::merge::rescope_record(ctx, record, arena_name.as_str(), &map)?;
                    }
                    if let Some(slot) = namespace
                        .arenas_mut()
                        .iter_mut()
                        .find(|(k, _)| k.as_str() == arena_name)
                        .map(|(_, v)| v)
                    {
                        *slot = records;
                    }
                }
            }
        }
        let native_text = TextReplacements::build(native_targets.iter())?;
        let geometry = std::mem::take(&mut ir.geometry);
        super::merge::extend_topology_parallel(
            ctx,
            &mut ir.geometry,
            geometry,
            &native_text,
            None,
            &map,
        )?;
        let mut model = std::mem::take(&mut ir.model);
        let attributes = std::mem::take(&mut model.attributes);
        let mut rewrite = Rekey {
            native_text: &native_text,
            ctx,
            map: &map,
        };
        ir.model.extend_rewritten(model, &mut rewrite)?;
        let workers = cadmpeg_core::parallelism();
        let mut done_attrs = 0_usize;
        if workers > 1 && attributes.len() >= 128 {
            let chunk_size = (attributes.len() / workers).clamp(32, 256);
            let chunks: Vec<_> = attributes.chunks(chunk_size).collect();
            let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
                let mut local_rewrite = Rekey {
                    native_text: &native_text,
                    ctx: local,
                    map: &map,
                };
                let mut out = Vec::with_capacity(chunk.len());
                for attr in *chunk {
                    out.push(local_rewrite.rewrite(attr.clone()).ok()?);
                }
                Some(out)
            });
            for (chunk, fork) in chunks.iter().zip(forks) {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                ir.model.attributes.extend(fork.value);
                done_attrs += chunk.len();
            }
        }
        if done_attrs < attributes.len() {
            ir.model.attributes.reserve(attributes.len() - done_attrs);
            for attr in attributes.into_iter().skip(done_attrs) {
                ir.model.attributes.push(rewrite.rewrite(attr)?);
            }
        }
        *joints = std::mem::take(joints)
            .into_iter()
            .map(|joint| rewrite.rewrite(joint))
            .collect::<Result<_, _>>()?;
        crate::tree::rename_bound(ctx, token, ir, &occurrences)?;

        let files = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| {
                matches!(
                    definition.storage,
                    Storage::File {
                        source: Some(_),
                        ..
                    }
                )
            })
            .map(|definition| definition.id.clone())
            .collect::<HashSet<_>>();
        self.apply_fidelity(fidelity, &map, &files)
    }

    fn apply_fidelity(
        &self,
        fidelity: &mut SourceFidelity,
        map: &(dyn Fn(&str) -> Option<String> + Sync),
        files: &HashSet<ProductDefinitionId>,
    ) -> Result<(), CodecError> {
        let mut annotations = std::mem::take(&mut fidelity.annotations);
        annotations
            .map_ids(|id| Ok(map(id).unwrap_or_else(|| id.to_owned())))?
            .map_err(CodecError::from)?;
        let provenance = std::mem::take(&mut annotations.provenance);
        let mut builder = AnnotationBuilder::resume(annotations);
        let workers = cadmpeg_core::parallelism();
        if workers > 1 && provenance.len() >= 128 {
            let entries: Vec<_> = provenance.into_iter().collect();
            let chunk_size = (entries.len() / workers).clamp(32, 256);
            let chunks: Vec<_> = entries.chunks(chunk_size).collect();
            let batches = crate::scoped::ordered(chunks.len(), |ci| {
                let mut cache: HashMap<&str, Result<StreamHandle, String>> = HashMap::new();
                let mut out = Vec::with_capacity(chunks[ci].len());
                for (id, prov) in chunks[ci] {
                    let handle = cache
                        .entry(prov.stream())
                        .or_insert_with(|| {
                            let stream = self
                                .map(prov.stream())
                                .unwrap_or_else(|| prov.stream().to_owned());
                            StreamName::try_from(stream)
                                .map(StreamHandle::new)
                                .map_err(|err| err.to_string())
                        })
                        .clone()?;
                    out.push((id, handle, prov.offset, prov.tag.as_deref()));
                }
                Ok::<_, String>(out)
            });
            for batch in batches {
                for (id, stream, offset, tag) in batch.map_err(CodecError::malformed)? {
                    builder.note(id.clone(), &stream, offset, tag);
                }
            }
        } else {
            let mut cache: HashMap<String, StreamHandle> = HashMap::new();
            for (id, provenance) in provenance {
                let handle = if let Some(cached) = cache.get(provenance.stream()) {
                    cached.clone()
                } else {
                    let stream = self
                        .map(provenance.stream())
                        .unwrap_or_else(|| provenance.stream().to_owned());
                    let handle = StreamHandle::new(
                        StreamName::try_from(stream).map_err(CodecError::malformed)?,
                    );
                    cache.insert(provenance.stream().to_owned(), handle.clone());
                    handle
                };
                builder.note(&id, &handle, provenance.offset, provenance.tag.as_deref());
            }
        }
        fidelity.annotations = builder.build();

        let moved = fidelity
            .retained_records()
            .iter()
            .filter_map(|(id, record)| {
                let target = map(id.as_str());
                let stream = self.map(record.stream());
                (target.is_some() || stream.is_some()).then(|| (id.clone(), target, stream))
            })
            .collect::<Vec<_>>();
        let mut removed_records = Vec::with_capacity(moved.len());
        for (id, target, stream) in moved {
            if let Some(record) = fidelity.remove_retained_record(id.as_str()) {
                removed_records.push((id, target, stream, record));
            }
        }
        let records = if workers > 1 && removed_records.len() >= 128 {
            let chunk_size = (removed_records.len() / workers).clamp(32, 256);
            let chunks: Vec<_> = removed_records.chunks(chunk_size).collect();
            let batches = crate::scoped::ordered(chunks.len(), |ci| {
                let mut out = Vec::with_capacity(chunks[ci].len());
                for (id, target, stream, record) in chunks[ci] {
                    let mut record = record.clone();
                    if let Some(stream) = stream {
                        record = record.with_owner(
                            StreamName::try_from(stream.clone()).map_err(|err| err.to_string())?,
                        );
                    }
                    let id = match target {
                        Some(target) => UnknownId::mint(target.clone())
                            .map_err(|error| format!("F3Z retained record {id}: {error}"))?,
                        None => id.clone(),
                    };
                    out.push((id, record));
                }
                Ok::<_, String>(out)
            });
            let mut records = Vec::with_capacity(removed_records.len());
            for batch in batches {
                records.extend(batch.map_err(CodecError::malformed)?);
            }
            records
        } else {
            let mut records = Vec::with_capacity(removed_records.len());
            for (id, target, stream, mut record) in removed_records {
                if let Some(stream) = stream {
                    record = record
                        .with_owner(StreamName::try_from(stream).map_err(CodecError::malformed)?);
                }
                let id = match target {
                    Some(target) => UnknownId::mint(target).map_err(|error| {
                        CodecError::malformed(format_args!("F3Z retained record {id}: {error}"))
                    })?,
                    None => id,
                };
                records.push((id, record));
            }
            records
        };
        for (id, record) in records {
            fidelity.insert_retained_record(id, record)?;
        }

        for (definition, digest) in std::mem::take(&mut fidelity.file_digests) {
            let definition = match map(definition.as_str()) {
                Some(target) => ProductDefinitionId::mint(target).map_err(CodecError::malformed)?,
                None => definition,
            };
            if files.contains(&definition) {
                fidelity.file_digests.insert(definition, digest);
            }
        }
        Ok(())
    }
}

/// Rewrites every identity of one entity that a member's scope holds.
struct Rekey<'r, 'a> {
    native_text: &'r TextReplacements<'r>,
    ctx: &'r DecodeContext<'a>,
    map: &'r dyn Fn(&str) -> Option<String>,
}

impl EntityRewrite for Rekey<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, CodecError> {
        let mut map =
            IdentityMap::new(|id: &str| Ok((self.map)(id).unwrap_or_else(|| id.to_owned())))
                .with_text_replacements(self.native_text);
        let rewritten = entity.rewrite_identities(self.ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

#[cfg(test)]
mod tests;
