// SPDX-License-Identifier: Apache-2.0
//! The source metadata of a component file on its way into the document that
//! places the file.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cadmpeg_core::CodecError;

use super::{duplicate_record, SourceFidelity};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{ProductDefinitionId, UnknownId};
use crate::provenance::{SourceOwner, StreamName};
use crate::source_fidelity::Moved;

impl SourceFidelity {
    /// Applies `identity` to the identities of the annotated and the retained
    /// records and of the component files, and `stream` to the stream names.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] where a moved identity has not the form of
    /// one, a moved stream name is empty, or two identities become one.
    pub fn rescope(&mut self, identity: Moved<'_>, stream: Moved<'_>) -> Result<(), CodecError> {
        self.annotations
            .map_ids(|id| Ok(identity(id).unwrap_or_else(|| id.to_owned())))?
            .map_err(CodecError::from)?;
        let mut names = HashMap::<Arc<StreamName>, Arc<StreamName>, FastBuildHasher>::default();
        for provenance in self.annotations.provenance.values_mut() {
            let name = provenance.stream_mut();
            if let Some(moved) = names.get(name) {
                *name = Arc::clone(moved);
                continue;
            }
            let moved = match stream(name.as_str()) {
                Some(moved) => {
                    Arc::new(StreamName::try_from(moved).map_err(CodecError::malformed)?)
                }
                None => Arc::clone(name),
            };
            names.insert(std::mem::replace(name, Arc::clone(&moved)), moved);
        }
        let mut retained = BTreeMap::new();
        for (id, mut record) in std::mem::take(&mut self.retained_records) {
            if let Some(owner) = stream(record.stream()) {
                record.stream = SourceOwner::from(owner);
            }
            let id = match identity(id.as_str()) {
                Some(moved) => UnknownId::mint(moved).map_err(|error| {
                    CodecError::malformed(format_args!("retained record {id}: {error}"))
                })?,
                None => id,
            };
            match retained.entry(id) {
                Entry::Vacant(entry) => entry.insert(record),
                Entry::Occupied(entry) => return Err(duplicate_record(entry.key()).into()),
            };
        }
        self.retained_records = retained;
        let mut digests = BTreeMap::new();
        for (file, digest) in std::mem::take(&mut self.file_digests) {
            let file = match identity(file.as_str()) {
                Some(moved) => ProductDefinitionId::mint(moved).map_err(CodecError::malformed)?,
                None => file,
            };
            match digests.entry(file) {
                Entry::Vacant(entry) => {
                    entry.insert(digest);
                }
                Entry::Occupied(entry) if *entry.get() == digest => {}
                Entry::Occupied(entry) => {
                    return Err(CodecError::malformed(format_args!(
                        "component file of {} has two digests",
                        entry.key()
                    )));
                }
            }
        }
        self.file_digests = digests;
        for ids in [
            &mut self.cadir_stubs,
            &mut self.cadir_dropped,
            &mut self.cadir_parts,
        ] {
            *ids = std::mem::take(ids)
                .into_iter()
                .map(|id| identity(&id).unwrap_or(id))
                .collect();
        }
        Ok(())
    }

    /// Keeps the annotations, the retained records, and the component files
    /// whose id `keep` selects.
    pub fn retain_records(&mut self, keep: &dyn Fn(&str) -> bool) {
        self.annotations.retain_entities(keep);
        self.retained_records.retain(|id, _| keep(id.as_str()));
        self.file_digests.retain(|file, _| keep(file.as_str()));
    }

    /// Appends the source metadata of a component file, with the digest of
    /// the file under `file`, its `File` definition. The codec digests of the
    /// component are those of a decode of the file alone, so they stay out.
    ///
    /// # Errors
    ///
    /// As [`Self::append`].
    pub fn append_component(
        &mut self,
        mut component: Self,
        file: Option<&ProductDefinitionId>,
    ) -> Result<(), CodecError> {
        let digest = std::mem::replace(&mut component.decode_digest, self.decode_digest.clone());
        if let Some(file) = file {
            component.file_digests.insert(file.clone(), digest);
        }
        component.codec_digests.clear();
        self.append(component)
    }
}
