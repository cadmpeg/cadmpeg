// SPDX-License-Identifier: Apache-2.0
//! Solid Edge compound directory access.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use cadmpeg_container::compound::ledger::{undecoded_streams, unopened};
use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
    CompoundStreamId,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::Part;
use cadmpeg_ir::ContainerSummary;

use crate::dialect;
use crate::family;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{TypeTable, TYPE_TABLE_STREAM};

const SITES_LIST: &str = "JSitesList";
const PSM_ROOTS: &str = "PSMroots";
const FAMILY_INFO: &str = "FamilyInfo";
const FAMILY_PUBLISH: &str = "FOAPublishData";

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
const FAMILY_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x04d6_13a0,
    0xa322,
    0x40b5,
    [0xa2, 0xa4, 0x36, 0xca, 0x0d, 0xe6, 0xf5, 0xd9],
);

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
            Ok(snapshot) if crate::container::is_drawing(ctx, &DocStreams::root(&snapshot))? => {
                Confidence::High
            }
            Err(error) if error.is_fatal() => return Err(error),
            _ => Confidence::No,
        },
    })
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<CompoundSnapshot<'a>, CodecError> {
    let classify = |snapshot: &CompoundSnapshot<'a>| {
        let found = evidence(|path| snapshot.entry(path).is_some(), snapshot.root_class())
            || crate::container::is_drawing(ctx, &DocStreams::root(snapshot))?;
        Ok(found.then_some(()))
    };
    let (snapshot, ()) = CompoundSnapshot::open_as(
        ctx,
        root,
        classify,
        "Solid Edge directory signature or root class is absent",
    )?;
    Ok(snapshot)
}

pub(crate) struct DocStreams<'s, 'a> {
    snapshot: &'s CompoundSnapshot<'a>,
    prefix: Option<String>,
    member: Option<family::Selection>,
    opened: Rc<RefCell<BTreeSet<CompoundStreamId>>>,
}

fn open_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    opened: &RefCell<BTreeSet<CompoundStreamId>>,
    entry: &CompoundStreamEntry,
) -> Result<Option<View<'a>>, CodecError> {
    opened.borrow_mut().insert(entry.id());
    readable(snapshot.open(ctx, entry))
}

impl<'s, 'a> DocStreams<'s, 'a> {
    pub(crate) fn root(snapshot: &'s CompoundSnapshot<'a>) -> Self {
        Self {
            snapshot,
            prefix: Some(String::new()),
            member: None,
            opened: Rc::default(),
        }
    }

    /// Keeps a stream out of [`DocStreams::undecoded_streams_loss`].
    pub(crate) fn account_for(&self, id: CompoundStreamId) {
        self.opened.borrow_mut().insert(id);
    }

    pub(crate) fn select(
        ctx: &DecodeContext<'a>,
        snapshot: &'s CompoundSnapshot<'a>,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        if snapshot.stream(SITES_LIST).is_some() {
            return Ok(Self::root(snapshot));
        }
        let opened = Rc::default();
        let name = match snapshot.stream(FAMILY_INFO) {
            Some(entry) => open_stream(ctx, snapshot, &opened, entry)?
                .and_then(|stream| family::active_name(stream.window())),
            None => None,
        };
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
                Some(entry) => open_stream(ctx, snapshot, &opened, entry)?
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
            opened,
        })
    }

    pub(crate) fn lists(&self, id: u32) -> bool {
        self.member
            .as_ref()
            .is_none_or(|member| member.listed.contains(&id))
    }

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

    pub(crate) fn excludes(&self, id: u32) -> bool {
        self.member
            .as_ref()
            .is_some_and(|member| member.excluded.contains(&id))
    }

    pub(crate) fn relative<'p>(&self, path: &'p str) -> Option<&'p str> {
        path.strip_prefix(self.prefix.as_deref()?)
    }

    pub(crate) fn stream(&self, path: &str) -> Option<&'s CompoundStreamEntry> {
        let prefix = self.prefix.as_deref()?;
        self.snapshot.stream(&format!("{prefix}{path}"))
    }

    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'a>,
        path: &str,
    ) -> Result<Option<View<'a>>, CodecError> {
        match self.stream(path) {
            Some(entry) => open_stream(ctx, self.snapshot, &self.opened, entry),
            None => Ok(None),
        }
    }

    pub(crate) fn read_unaccounted(
        &self,
        ctx: &DecodeContext<'a>,
        path: &str,
    ) -> Result<Option<(CompoundStreamId, View<'a>)>, CodecError> {
        let Some(entry) = self.stream(path) else {
            return Ok(None);
        };
        Ok(readable(self.snapshot.open(ctx, entry))?.map(|view| (entry.id(), view)))
    }

    pub(crate) fn embedded(&self, site: u32) -> Option<Self> {
        let embedded = Self {
            snapshot: self.snapshot,
            prefix: Some(format!("{}JSite{site}/", self.prefix.as_deref()?)),
            member: None,
            opened: Rc::clone(&self.opened),
        };
        embedded.stream(PSM_ROOTS).is_some().then_some(embedded)
    }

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

    pub(crate) fn entries(&self) -> &'s [CompoundEntry] {
        self.snapshot.entries()
    }

    pub(crate) fn open(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<View<'a>, CodecError> {
        self.account_for(entry.id());
        self.snapshot.open(ctx, entry)
    }

    /// Opens a stream whose sector chain can be followed. The inner error
    /// states why the stream is not read.
    pub(crate) fn open_bounded(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<Result<View<'a>, String>, CodecError> {
        self.account_for(entry.id());
        self.snapshot.open_bounded(ctx, entry, u64::MAX)
    }

    /// Opens a stream whose failure costs that stream alone.
    pub(crate) fn open_part(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<Result<View<'a>, CodecError>, CodecError> {
        self.account_for(entry.id());
        ctx.run_part(|| self.snapshot.open_part(ctx, entry))
    }

    /// The outcome of a stream that [`DocStreams::open_part`] refuses.
    pub(crate) fn unopened(
        &self,
        entry: &CompoundStreamEntry,
        part: impl FnOnce(&'a [u8]) -> Part<'a>,
        error: &CodecError,
    ) -> Result<PartOutcome<'a>, CodecError> {
        unopened(self.snapshot, entry, part, error)
    }

    pub(crate) fn undecoded_streams_loss(&self) -> Option<LossNote> {
        let opened = self.opened.borrow();
        undecoded_streams(self.snapshot, |stream| {
            let path = stream.path();
            opened.contains(&stream.id())
                || matches!(
                    path,
                    SITES_LIST | PSM_ROOTS | FAMILY_PUBLISH | "JDraftViewerInfo/JDraftDocumentInfo"
                )
                || path.ends_with("/PSMroots")
                || path.ends_with("/JSitesList")
        })
        .map(|text| SolidEdgeLossCode::ContainerStreamsUndecoded.note(text))
    }
}

pub(crate) fn deviation_losses<'s>(
    snapshot: &'s CompoundSnapshot<'_>,
    given_up: &'s [CompoundStreamId],
) -> impl Iterator<Item = LossNote> + 's {
    snapshot
        .deviation_notes(|id| given_up.contains(&id))
        .map(|note| SolidEdgeLossCode::ContainerNoncanonical.note(note))
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let snapshot = open(ctx, root)?;
    let losses = deviation_losses(&snapshot, &[]).collect();
    Ok(snapshot.summary(dialect::layers(), losses, Vec::new()))
}

pub(crate) fn is_drawing<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
) -> Result<bool, CodecError> {
    let Some(entry) = snapshot.stream(TYPE_TABLE_STREAM) else {
        return Ok(false);
    };
    let Some(bytes) = readable(snapshot.open(ctx, entry))? else {
        return Ok(false);
    };
    Ok(TypeTable::parse(bytes.window()).is_some_and(|types| types.has_class("JSheets Object")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
