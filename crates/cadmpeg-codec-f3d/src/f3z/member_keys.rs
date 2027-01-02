// SPDX-License-Identifier: Apache-2.0
//! Definition keys of archive members
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).
//!
//! The merge qualifies the records of each member by the scope of the
//! placement it reads the member at. This pass gives each member the key
//! that its archive path states, so that the key of a member does not
//! change with the order or the number of its placements.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::TextReplacements;
use cadmpeg_ir::SourceFidelity;

use super::merge::{InstanceScopes, Replaced};
use cadmpeg_f3d_native::ids::{
    member_definition_id, member_definition_key, member_key, MEMBER_DEFINITION_SCOPE, SCHEME_PREFIX,
};
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;

pub(super) struct MemberKeys {
    keys: HashMap<String, String, FastBuildHasher>,
    read: HashSet<String, FastBuildHasher>,
    placers: HashMap<String, Option<String>, FastBuildHasher>,
    replaced: HashMap<String, String, FastBuildHasher>,
}

impl MemberKeys {
    pub(super) fn new(
        model: &Model,
        instance_scopes: &InstanceScopes,
        replaced: &Replaced,
    ) -> Self {
        let definitions = model
            .product_definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect::<HashMap<_, _, FastBuildHasher>>();
        let prototypes = model
            .occurrences
            .iter()
            .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
            .collect::<HashMap<_, _, FastBuildHasher>>();
        let mut keys = HashMap::default();
        let mut read = HashSet::default();
        let mut placing_scopes = HashMap::<String, Vec<Option<&str>>, FastBuildHasher>::default();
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
        let mut members = Self {
            keys,
            read,
            placers,
            replaced: HashMap::default(),
        };
        members.replaced = replaced
            .iter()
            .map(|(document, definition)| {
                let definition = definition.as_str();
                let stated = members.map(definition);
                (
                    document.as_str().to_owned(),
                    stated.unwrap_or_else(|| definition.to_owned()),
                )
            })
            .collect();
        members
    }

    /// The replaced definition that `text` starts with, and the one in its place.
    fn replaced_at(&self, text: &str) -> Option<(&str, &str)> {
        let end = text
            .find(|c: char| !c.is_ascii_alphanumeric() && !".:#@%/_-".contains(c))
            .unwrap_or(text.len());
        let token = &text[..end];
        // A sentence ends in characters that an identity can hold.
        [token, token.trim_end_matches(['.', ':'])]
            .into_iter()
            .find_map(|id| self.replaced.get_key_value(id))
            .map(|(document, definition)| (document.as_str(), definition.as_str()))
    }

    pub(super) fn map(&self, id: &str) -> Option<String> {
        if let Some(definition) = self.replaced.get(id) {
            return Some(definition.clone());
        }
        if let Some(read_at) = member_definition_key(id) {
            let key = self.keys.get(read_at)?;
            let placer = self.placers.get(read_at)?;
            return member_definition_id(placer.as_deref(), key)
                .ok()
                .map(|id| id.as_str().to_owned());
        }
        let scope = member_key(id)?;
        let key = self.keys.get(scope)?;
        let alone_start = SCHEME_PREFIX
            .len()
            .checked_add(scope.len())?
            .checked_add(1)?;
        let alone = id.get(alone_start..)?;
        Some(format!("{SCHEME_PREFIX}{key}@{alone}"))
    }

    fn map_identity(
        &self,
        id: &Identity,
        occurrences: &HashMap<String, String, FastBuildHasher>,
    ) -> Result<Option<Identity>, CodecError> {
        if let Some(target) = occurrences
            .get(id.as_str())
            .or_else(|| self.replaced.get(id.as_str()))
        {
            return Identity::new(target.clone())
                .map(Some)
                .map_err(CodecError::malformed);
        }
        if let Some(read_at) = member_definition_key(id.as_str()) {
            let Some(key) = self.keys.get(read_at) else {
                return Ok(None);
            };
            let Some(placer) = self.placers.get(read_at) else {
                return Ok(None);
            };
            return Ok(member_definition_id(placer.as_deref(), key)
                .ok()
                .map(Identity::from));
        }
        let Some(scope) = member_key(id.as_str()) else {
            return Ok(None);
        };
        let Some(key) = self.keys.get(scope) else {
            return Ok(None);
        };
        if let Some(rescoped) = id.rescope_prefix(SCHEME_PREFIX, scope, key) {
            return Ok(Some(rescoped));
        }
        let alone_start = SCHEME_PREFIX
            .len()
            .checked_add(scope.len())
            .and_then(|len| len.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3Z member key offset overflow"))?;
        let alone = id
            .as_str()
            .get(alone_start..)
            .ok_or_else(|| CodecError::malformed("F3Z member key offset out of bounds"))?;
        Identity::new(format!("{SCHEME_PREFIX}{key}@{alone}"))
            .map(Some)
            .map_err(CodecError::malformed)
    }

    pub(super) fn map_prefix(&self, prefix: &str) -> Option<String> {
        let key = self.keys.get(prefix.strip_suffix('@')?)?;
        Some(format!("{key}@"))
    }

    fn rekey_text(&self, text: &str) -> Result<Option<String>, CodecError> {
        let definition = MEMBER_DEFINITION_SCOPE;
        super::merge::rewrite_scheme_ids(text, false, |full, head, after| {
            if let Some((document, definition)) = self.replaced_at(full) {
                let span = document.len().checked_sub(SCHEME_PREFIX.len())?;
                return Some((span, definition.strip_prefix(SCHEME_PREFIX)?.to_owned()));
            }
            let local = after
                .strip_prefix('@')
                .unwrap_or(&full[SCHEME_PREFIX.len()..]);
            let read_at = local.strip_prefix(definition).and_then(|tail| {
                self.read
                    .iter()
                    .filter(|scope| tail.starts_with(scope.as_str()))
                    .max_by_key(|scope| scope.len())
            });
            match read_at {
                Some(read_at) => {
                    let prefix_len = full
                        .len()
                        .checked_sub(SCHEME_PREFIX.len())?
                        .checked_sub(local.len())?;
                    let span = prefix_len
                        .checked_add(definition.len())?
                        .checked_add(read_at.len())?;
                    let end = SCHEME_PREFIX.len().checked_add(span)?;
                    let target = self
                        .map(full.get(..end)?)
                        .and_then(|id| id.strip_prefix(SCHEME_PREFIX).map(str::to_owned))?;
                    Some((span, target))
                }
                None if after.starts_with('@') => Some((head.len(), self.keys.get(head)?.clone())),
                None => None,
            }
        })
    }

    /// The new identity of each occurrence, by the identity that it had.
    pub(super) fn apply(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut cadmpeg_ir::CadIr,
        joints: &mut Vec<ScopeJoint>,
        fidelity: &mut SourceFidelity,
        losses: &mut [LossNote],
    ) -> Result<HashMap<String, String, FastBuildHasher>, CodecError> {
        if self.keys.is_empty() && self.replaced.is_empty() {
            return Ok(HashMap::default());
        }
        super::merge::rescope_losses(
            losses,
            |stream| self.map(stream),
            |message| self.rekey_text(message),
            |id| Ok(self.rekey_text(id)?.unwrap_or_else(|| id.to_owned())),
        )?;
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
                instance = instance.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3Z occurrence instance ordinal overflow")
                })?;
                free = format!("{target}/instance-{instance}");
            }
            occurrences.insert(id.to_owned(), free);
        }
        let map = |id: &str| occurrences.get(id).cloned().or_else(|| self.map(id));

        let mut native_targets = BTreeMap::new();
        if ir.native.own(token).is_some() {
            let namespace = ir.native.own_mut(token);
            let arenas = namespace
                .arenas()
                .iter()
                .map(|(name, records)| (name.as_str(), records.as_slice()))
                .collect::<Vec<_>>();
            let mut rescoped = arenas
                .iter()
                .map(|(_, records)| Vec::with_capacity(records.len()))
                .collect::<Vec<Vec<cadmpeg_ir::NativeRecord>>>();
            let chunks = super::merge::map_arena_chunks(ctx, &arenas, |ctx, name, records| {
                let mut rescoped = Vec::with_capacity(records.len());
                let mut targets = Vec::new();
                for record in records {
                    let target_id = match self.map_identity(record.identity(), &occurrences)? {
                        Some(target_id) => {
                            targets.push((record.id().to_owned(), target_id.as_str().to_owned()));
                            target_id
                        }
                        None => record.identity().clone(),
                    };
                    rescoped.push(super::native_ids::rescope_record_with_id(
                        ctx, record, name, target_id, &map,
                    )?);
                }
                Ok((rescoped, targets))
            })?;
            for (at, (records, targets)) in chunks {
                rescoped[at].extend(records);
                native_targets.extend(targets);
            }
            for (records, rescoped) in namespace.arenas_mut().values_mut().zip(rescoped) {
                *records = rescoped;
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
        let mut rewrite = super::merge::MemberRewrite {
            native_text: &native_text,
            ctx,
            map: &map,
        };
        ir.model.extend_rewritten(model, &mut rewrite)?;
        let workers = cadmpeg_core::parallelism();
        let rewritten = if attributes.len() >= 128 {
            let chunk_size = attributes
                .len()
                .checked_div(workers)
                .ok_or_else(|| CodecError::malformed("F3Z worker count is zero"))?
                .clamp(32, 256);
            let chunks = attributes.chunks(chunk_size).collect::<Vec<_>>();
            ctx.fork_prefix(workers, &chunks, |ctx, chunk| {
                let mut rewrite = super::merge::MemberRewrite {
                    native_text: &native_text,
                    ctx,
                    map: &map,
                };
                chunk
                    .iter()
                    .map(|attribute| rewrite.rewrite(attribute.clone()).ok())
                    .collect::<Option<Vec<_>>>()
            })
        } else {
            Vec::new()
        };
        let done = rewritten.iter().map(Vec::len).sum();
        ir.model.attributes.reserve(attributes.len());
        ir.model.attributes.extend(rewritten.into_iter().flatten());
        for attribute in attributes.into_iter().skip(done) {
            ir.model.attributes.push(rewrite.rewrite(attribute)?);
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
            .collect::<HashSet<_, FastBuildHasher>>();
        fidelity.rescope(&map, &|stream| self.map(stream))?;
        fidelity
            .file_digests
            .retain(|definition, _| files.contains(definition));
        Ok(occurrences)
    }
}

#[cfg(test)]
mod tests;
