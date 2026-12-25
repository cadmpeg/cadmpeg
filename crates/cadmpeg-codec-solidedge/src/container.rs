// SPDX-License-Identifier: Apache-2.0
//! Solid Edge compound directory access.

use std::collections::BTreeSet;

use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect;
use crate::family;
use crate::loss::SolidEdgeLossCode;

/// Root entries that identify a Solid Edge document.
const SITES_LIST: &str = "JSitesList";
const PSM_ROOTS: &str = "PSMroots";
/// Root entries that identify a family-of-assemblies document.
const FAMILY_INFO: &str = "FamilyInfo";
const FAMILY_PUBLISH: &str = "FOAPublishData";

/// Root storage classes of part, sheet-metal, and assembly documents.
const DOCUMENT_CLASSES: [CompoundClassId; 3] = [
    CompoundClassId::from_guid(
        0x23c5_2e80,
        0x4698,
        0x11ce,
        [0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02],
    ),
    CompoundClassId::from_guid(
        0xdd85_22e0,
        0x2375,
        0x11d0,
        [0xac, 0x05, 0x08, 0x00, 0x36, 0xfd, 0x18, 0x02],
    ),
    CompoundClassId::from_guid(
        0x00c6_bf00,
        0x483b,
        0x11ce,
        [0x95, 0x1a, 0x08, 0x00, 0x36, 0x01, 0xbe, 0x52],
    ),
];
/// Root storage class of a family-of-assemblies document.
const FAMILY_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x04d6_13a0,
    0xa322,
    0x40b5,
    [0xa2, 0xa4, 0x36, 0xca, 0x0d, 0xe6, 0xf5, 0xd9],
);

/// Whether a directory is that of a document or of a family; `has` states
/// whether it holds a path.
fn evidence(has: impl Fn(&str) -> bool, class: CompoundClassId) -> bool {
    (has(SITES_LIST)
        && has(PSM_ROOTS)
        && (DOCUMENT_CLASSES.contains(&class) || has("JDraftViewerInfo/JDraftDocumentInfo")))
        || (class == FAMILY_CLASS && has(FAMILY_INFO) && has(FAMILY_PUBLISH))
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
        CompoundPrefixProbe::DirectoryEvidence { paths, root_class }
            if evidence(|path| paths.has(path), root_class) =>
        {
            Confidence::High
        }
        _ => match CompoundSnapshot::new(ctx, prefix) {
            Ok(snapshot) if crate::drawing::is_drawing(ctx, &snapshot)? => Confidence::High,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            _ => Confidence::No,
        },
    })
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<CompoundSnapshot<'a>, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    if !evidence(|path| snapshot.entry(path).is_some(), snapshot.root_class())
        && !crate::drawing::is_drawing(ctx, &snapshot)?
    {
        return Err(CodecError::WrongFormat(
            "Solid Edge directory signature or root class is absent".into(),
        ));
    }
    Ok(snapshot)
}

/// The storage whose streams make up the document: the root of an ordinary
/// document, the active member storage of a family of assemblies.
pub(crate) struct DocStreams<'s, 'a> {
    snapshot: &'s CompoundSnapshot<'a>,
    /// The storage path with its trailing separator; empty at the root. `None`
    /// when the family names no member storage.
    prefix: Option<String>,
    /// The occurrences the active family member lists and excludes; `None`
    /// places every occurrence of the storage and excludes none.
    member: Option<family::Selection>,
}

/// The bytes of `entry`, or `None` where the stream does not open.
fn readable<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
) -> Result<Option<View<'a>>, CodecError> {
    match snapshot.open(ctx, entry) {
        Ok(stream) => Ok(Some(stream)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

impl<'s, 'a> DocStreams<'s, 'a> {
    /// The streams of a document at the root of `snapshot`.
    pub(crate) fn root(snapshot: &'s CompoundSnapshot<'a>) -> Self {
        Self {
            snapshot,
            prefix: Some(String::new()),
            member: None,
        }
    }

    /// Select the member of `snapshot`. A family document with no readable
    /// active member adds `family.member-unread` and states no streams.
    pub(crate) fn select(
        ctx: &DecodeContext<'a>,
        snapshot: &'s CompoundSnapshot<'a>,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        if snapshot.stream(SITES_LIST).is_some() {
            return Ok(Self::root(snapshot));
        }
        let name = match snapshot.stream(FAMILY_INFO) {
            Some(entry) => readable(ctx, snapshot, entry)?
                .and_then(|stream| family::active_name(stream.window())),
            None => None,
        };
        // Lookup ignores case; the prefix takes the spelling of the storage.
        let prefix = name
            .as_deref()
            .filter(|name| !name.contains('/'))
            .filter(|name| snapshot.stream(&format!("{name}/{PSM_ROOTS}")).is_some())
            .and_then(|name| snapshot.stream(&format!("{name}/{SITES_LIST}")))
            .and_then(|sites| sites.path().split_once('/'))
            .map(|(storage, _)| format!("{storage}/"));
        if prefix.is_none() {
            losses.push(SolidEdgeLossCode::FamilyMemberUnread.note(
                "the family of assemblies names no member storage that holds the document \
                 streams; no member is read",
            ));
        }
        let mut member = None;
        if let (Some(name), Some(_)) = (&name, &prefix) {
            let table = match snapshot.stream(family::MEMBERS_PATH) {
                Some(entry) => readable(ctx, snapshot, entry)?
                    .and_then(|stream| family::select(stream.window(), name)),
                None => None,
            };
            match &table {
                None => losses.push(SolidEdgeLossCode::FamilyMemberUnread.note(
                    "the member table has no readable record for the active member; every \
                     occurrence of the member storage is kept",
                )),
                Some(selection) if selection.unresolved => {
                    losses.push(SolidEdgeLossCode::FamilyMemberUnread.note(
                        "the member table does not determine the active member; the record of \
                         the member that FamilyInfo names is read",
                    ));
                }
                Some(_) => {}
            }
            if table
                .as_ref()
                .is_some_and(|selection| selection.has_replacements)
            {
                losses.push(SolidEdgeLossCode::FamilyReplacementAssumed.note(
                    "the member record has replacement triples; the member storage supplies \
                     the reference objects and the triples are skipped",
                ));
            }
            member = table;
        }
        Ok(Self {
            snapshot,
            prefix,
            member,
        })
    }

    /// Whether the active member places the occurrence object `id`.
    pub(crate) fn lists(&self, id: u32) -> bool {
        self.member
            .as_ref()
            .is_none_or(|member| member.listed.contains(&id))
    }

    /// Charge the occurrence objects on which the record of the active member
    /// and the references `stored` of the member storage disagree.
    pub(crate) fn charge_mismatch(&self, stored: &[u32], losses: &mut Vec<LossNote>) {
        let Some(member) = &self.member else {
            return;
        };
        let stored: BTreeSet<u32> = stored.iter().copied().collect();
        for id in stored.difference(&member.listed) {
            losses.push(SolidEdgeLossCode::FamilyOccurrenceMismatch.note(format!(
                "the member storage references occurrence object {id:#x} and the record of the \
                 active member does not list it; it is read as no occurrence of the member"
            )));
        }
        for id in member.listed.difference(&stored) {
            let state = if member.excluded.contains(id) {
                "excludes"
            } else {
                "places"
            };
            losses.push(SolidEdgeLossCode::FamilyOccurrenceMismatch.note(format!(
                "the record of the active member lists occurrence object {id:#x}, which it \
                 {state}, and the member storage does not reference it; it is not transferred"
            )));
        }
    }

    /// Whether the active member excludes the occurrence object `id`.
    pub(crate) fn excludes(&self, id: u32) -> bool {
        self.member
            .as_ref()
            .is_some_and(|member| member.excluded.contains(&id))
    }

    /// `path` relative to the storage of the member; `None` outside it.
    pub(crate) fn relative<'p>(&self, path: &'p str) -> Option<&'p str> {
        path.strip_prefix(self.prefix.as_deref()?)
    }

    /// The stream `path` of the member.
    pub(crate) fn stream(&self, path: &str) -> Option<&'s CompoundStreamEntry> {
        let prefix = self.prefix.as_deref()?;
        self.snapshot.stream(&format!("{prefix}{path}"))
    }

    /// The bytes of the stream `path` of the member, or `None` where the
    /// member holds no such stream or the stream does not open.
    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'a>,
        path: &str,
    ) -> Result<Option<View<'a>>, CodecError> {
        match self.stream(path) {
            Some(entry) => readable(ctx, self.snapshot, entry),
            None => Ok(None),
        }
    }

    /// The document that the storage of site `site` embeds, or `None` where
    /// the storage holds no object store.
    pub(crate) fn embedded(&self, site: u32) -> Option<Self> {
        let embedded = Self {
            snapshot: self.snapshot,
            prefix: Some(format!("{}JSite{site}/", self.prefix.as_deref()?)),
            member: None,
        };
        embedded.stream(PSM_ROOTS).is_some().then_some(embedded)
    }

    /// The number of `JSite<N>` storages, each the site of a referenced
    /// document.
    pub(crate) fn site_storages(&self) -> usize {
        let Some(prefix) = self.prefix.as_deref() else {
            return 0;
        };
        self.snapshot
            .entries()
            .iter()
            .filter(|entry| {
                matches!(entry, CompoundEntry::Storage(_))
                    && entry
                        .path()
                        .strip_prefix(prefix)
                        .and_then(|path| path.strip_prefix("JSite"))
                        .is_some_and(|suffix| {
                            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
                        })
            })
            .count()
    }

    /// All directory entries of the compound container.
    pub(crate) fn entries(&self) -> &'s [CompoundEntry] {
        self.snapshot.entries()
    }

    /// Open a stream of the snapshot.
    pub(crate) fn open(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<View<'a>, CodecError> {
        self.snapshot.open(ctx, entry)
    }
}

/// One loss for each deviation of the compound file.
pub(crate) fn deviation_losses<'s>(
    snapshot: &'s CompoundSnapshot<'_>,
) -> impl Iterator<Item = LossNote> + 's {
    snapshot
        .deviation_notes(|_| false)
        .map(|note| SolidEdgeLossCode::ContainerNoncanonical.note(note))
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let snapshot = open(ctx, root)?;
    let losses = deviation_losses(&snapshot).collect();
    Ok(ContainerSummary::classified(
        dialect::layers(),
        ContainerKind::Cfb,
        snapshot.container_entries(|entry| match entry {
            CompoundEntry::Storage(_) => ContainerRole::Storage,
            CompoundEntry::Stream(_) => ContainerRole::Stream,
        }),
        losses,
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_directory_identifies_content_without_opening_streams() {
        let paths = [
            "PSMroots",
            "JSitesList",
            "JDraftViewerInfo/JDraftDocumentInfo",
        ];
        assert!(evidence(
            |path| paths.contains(&path),
            crate::test_support::OTHER
        ));
        assert!(!evidence(
            |path| paths[..2].contains(&path),
            crate::test_support::OTHER
        ));
    }

    #[test]
    fn a_resource_limit_of_the_second_directory_read_ends_detection() {
        use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

        let bytes = cadmpeg_test_support::compound::compound_fixture();
        let mut refused = 0;
        for limit in 0.. {
            let mut policy = DecodePolicy::default();
            policy.limits.max_retained_bytes = limit;
            let read = |detecting: bool| {
                let arena = DecodeArena::new();
                let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)?;
                if detecting {
                    detect(&ctx, root).map(|_| ())
                } else {
                    CompoundSnapshot::new(&ctx, root).map(|_| ())
                }
            };
            if read(false).is_ok() {
                break;
            }
            assert!(matches!(read(true), Err(CodecError::ResourceLimit(_))));
            refused += 1;
        }
        assert!(refused > 0);
    }
}
