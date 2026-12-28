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
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, TextReplacements};
use cadmpeg_ir::SourceFidelity;

use super::merge::InstanceScopes;
use cadmpeg_f3d_native::ids::{
    member_definition_id, member_definition_key, member_key, MEMBER_DEFINITION_SCOPE, SCHEME_PREFIX,
};
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;

pub(super) struct MemberKeys {
    keys: HashMap<String, String, FastBuildHasher>,
    read: HashSet<String, FastBuildHasher>,
    placers: HashMap<String, Option<String>, FastBuildHasher>,
}

impl MemberKeys {
    pub(super) fn new(model: &Model, instance_scopes: &InstanceScopes) -> Self {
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
        Self {
            keys,
            read,
            placers,
        }
    }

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

    fn map_identity(
        &self,
        id: &Identity,
        occurrences: &HashMap<String, String, FastBuildHasher>,
    ) -> Result<Option<Identity>, CodecError> {
        if let Some(target) = occurrences.get(id.as_str()) {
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
        let alone = &id.as_str()[SCHEME_PREFIX.len() + scope.len() + 1..];
        Identity::new(format!("{SCHEME_PREFIX}{key}@{alone}"))
            .map(Some)
            .map_err(CodecError::malformed)
    }

    pub(super) fn map_prefix(&self, prefix: &str) -> Option<String> {
        let key = self.keys.get(prefix.strip_suffix('@')?)?;
        Some(format!("{key}@"))
    }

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
            cadmpeg_ir::unknown::part::rescope_stream(loss, &|stream| self.map(stream))?;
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
                    if let Some(target_id) = self.map_identity(record.identity(), &occurrences)? {
                        targets.push((record.id().to_owned(), target_id.as_str().to_owned()));
                        rescoped.push(super::native_ids::rescope_record_with_id(
                            ctx, record, name, target_id, &map,
                        )?);
                    } else {
                        rescoped.push(record.clone());
                    }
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
        let mut rewrite = Rekey {
            native_text: &native_text,
            ctx,
            map: &map,
        };
        ir.model.extend_rewritten(model, &mut rewrite)?;
        let workers = cadmpeg_core::parallelism();
        let rewritten = if attributes.len() >= 128 {
            let chunks = attributes
                .chunks((attributes.len() / workers).clamp(32, 256))
                .collect::<Vec<_>>();
            ctx.fork_prefix(workers, &chunks, |ctx, chunk| {
                let mut rewrite = Rekey {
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
        Ok(())
    }
}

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
