// SPDX-License-Identifier: Apache-2.0
//! Archive member resolution of manifest references by document identity.
//!
//! A member without `RedirectionsStream.dat` names its references by the
//! absolute path of the authoring cache, which no archive member carries. The
//! archive's `DesignDescription.json` states the lineage URN and the version
//! URN of every member, so a reference resolves to the member whose pair
//! equals the reference's pair.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::ExternalDocument;

use super::{message_name, XrefTable};
use crate::loss::F3dLossCode;
use crate::records::xref::RequiredXrefText;

/// Archive members by `(lineage URN, version URN)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LineageMembers {
    members: BTreeMap<(String, String), Vec<RequiredXrefText>>,
    /// Every entry name of the archive.
    entries: BTreeSet<String>,
}

impl LineageMembers {
    /// Index the members of `identities` that satisfy `is_member` and state
    /// both URNs. `entries` lists every entry name of the archive.
    pub(crate) fn new<'a>(
        identities: &BTreeMap<String, ExternalDocument>,
        entries: impl Iterator<Item = &'a str>,
        is_member: impl Fn(&str) -> bool,
    ) -> Self {
        let mut members = BTreeMap::<(String, String), Vec<RequiredXrefText>>::new();
        for (path, identity) in identities {
            let (Some(lineage), Some(version)) = (&identity.document_id, &identity.version) else {
                continue;
            };
            if !is_member(path) {
                continue;
            }
            let Ok(name) = RequiredXrefText::try_from(path.clone()) else {
                continue;
            };
            members
                .entry((lineage.as_str().to_owned(), version.as_str().to_owned()))
                .or_default()
                .push(name);
        }
        Self {
            members,
            entries: entries.map(str::to_owned).collect(),
        }
    }

    /// Whether the archive has an entry named `path`.
    fn lists(&self, path: &str) -> bool {
        self.entries.contains(path)
    }

    /// The members stating both URNs.
    fn candidates(&self, lineage: &str, version: &str) -> &[RequiredXrefText] {
        self.members
            .get(&(lineage.to_owned(), version.to_owned()))
            .map_or(&[], Vec::as_slice)
    }
}

/// Resolve each reference path of `table` that names no archive member, and
/// whose identity pair equals that of exactly one archive member, to that
/// member, and charge one loss per resolved path. A path that is an archive
/// member, a reference without identity, and a reference without exactly one
/// match keep their path. A reference whose pair more than one member states
/// charges one loss that names the candidate count.
pub(super) fn resolve(table: &mut XrefTable, index: &LineageMembers) {
    let mut resolved = BTreeMap::<String, RequiredXrefText>::new();
    let mut ambiguous = BTreeMap::<String, usize>::new();
    for path in table.paths() {
        if resolved.contains_key(path) || ambiguous.contains_key(path) || index.lists(path) {
            continue;
        }
        let Some(identity) = table.documents.get(path) else {
            continue;
        };
        let (Some(lineage), Some(version)) = (&identity.document_id, &identity.version) else {
            continue;
        };
        match index.candidates(lineage.as_str(), version.as_str()) {
            [] => {}
            [member] => {
                resolved.insert(path.to_owned(), member.clone());
            }
            candidates => {
                ambiguous.insert(path.to_owned(), candidates.len());
            }
        }
    }
    let known = table
        .paths()
        .chain(resolved.values().map(RequiredXrefText::as_str))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let name_of = |path: &str| message_name(path, known.iter().map(String::as_str)).into_owned();
    for (path, count) in &ambiguous {
        let name = name_of(path.as_str());
        table.identity_losses.push(F3dLossCode::XrefLineageAmbiguous.note(format!(
            "reference {name}: {count} archive members state its lineage and version URN; the reference keeps its path"
        )));
    }
    for (path, member) in &resolved {
        let member = member.as_str();
        let (name, member_name) = (name_of(path.as_str()), name_of(member));
        table.identity_losses.push(F3dLossCode::XrefRedirectionFromLineage.note(format!(
            "reference {name}: resolved to archive member {member_name} by lineage and version URN; the document has no RedirectionsStream.dat"
        )));
        if let Some(identity) = table.documents.remove(path) {
            table.documents.entry(member.to_owned()).or_insert(identity);
        }
    }
    let references = table
        .references
        .iter_mut()
        .map(|reference| &mut reference.relative_path);
    let derived = table
        .derived_references
        .iter_mut()
        .map(|reference| &mut reference.relative_path);
    for path in references.chain(derived) {
        if let Some(member) = resolved.get(path.as_str()) {
            *path = member.clone();
        }
    }
}
