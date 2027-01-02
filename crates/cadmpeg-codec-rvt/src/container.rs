// SPDX-License-Identifier: Apache-2.0
//! Autodesk Revit compound file detection, opening, and container inspection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::{
    CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::basic_file_info::{self, BasicFileInfo, MAX_BASIC_FILE_INFO_BYTES};
use crate::dialect::{self, DocumentKind};
use crate::loss::RvtLossCode;

pub(crate) const BASIC_FILE_INFO: &str = "BasicFileInfo";
pub(crate) const REVIT_PREVIEW: &str = "RevitPreview4.0";
pub(crate) const TRANSMISSION_DATA: &str = "TransmissionData";
pub(crate) const PROJECT_INFORMATION: &str = "ProjectInformation";
pub(crate) const PART_ATOM: &str = "PartAtom";
pub(crate) const CONTENTS: &str = "Contents";
pub(crate) const GLOBAL_PREFIX: &str = "Global/";
pub(crate) const FORMATS_PREFIX: &str = "Formats/";
pub(crate) const PARTITIONS_PREFIX: &str = "Partitions/";

const SECONDARY_MARKERS: [&str; 8] = [
    REVIT_PREVIEW,
    TRANSMISSION_DATA,
    PROJECT_INFORMATION,
    PART_ATOM,
    "Global/Latest",
    "Global/ElemTable",
    "Global/History",
    "Formats/Latest",
];

fn has_revit_evidence(has: impl Fn(&str) -> bool) -> bool {
    (has(BASIC_FILE_INFO) && SECONDARY_MARKERS.iter().any(|marker| has(marker)))
        || (has("Formats/Latest")
            && has("Global/ElemTable")
            && (has("Global/History") || has(REVIT_PREVIEW))
            && has(CONTENTS))
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
        CompoundPrefixProbe::DirectoryEvidence { paths, .. }
            if has_revit_evidence(|path| paths.has(path)) =>
        {
            Confidence::High
        }
        _ => Confidence::No,
    })
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<CompoundSnapshot<'a>, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    if !has_revit_evidence(|path| snapshot.entry(path).is_some()) {
        return Err(CodecError::WrongFormat(
            "Autodesk Revit compound directory signature is absent".into(),
        ));
    }
    Ok(snapshot)
}

pub(crate) fn classify_kind(
    snapshot: &CompoundSnapshot<'_>,
    basic_info: Option<&BasicFileInfo>,
) -> DocumentKind {
    let has_part_atom = snapshot.stream(PART_ATOM).is_some();
    let has_project_info = snapshot.stream(PROJECT_INFORMATION).is_some();
    match (has_project_info, has_part_atom) {
        (false, true) => DocumentKind::Family,
        (true, false) => DocumentKind::Project,
        _ => {
            let is_family_path = basic_info
                .and_then(|info| info.last_save_path.as_deref())
                .is_some_and(|path| {
                    path.rsplit_once('.').is_some_and(|(_, ext)| {
                        ext.eq_ignore_ascii_case("rfa") || ext.eq_ignore_ascii_case("rft")
                    })
                });
            if is_family_path {
                DocumentKind::Family
            } else {
                DocumentKind::Project
            }
        }
    }
}

pub(crate) fn read_bounded_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    max_bytes: u64,
) -> Result<Result<View<'a>, String>, CodecError> {
    let length = entry.logical_size();
    if length > max_bytes {
        return Ok(Err(format!(
            "stream `{}` ({length} bytes) exceeds admission bound ({max_bytes} bytes)",
            entry.path()
        )));
    }
    if let Some(chain_err) = entry.chain_error() {
        return Ok(Err(format!(
            "stream `{}` has a damaged sector chain ({chain_err})",
            entry.path()
        )));
    }
    match ctx.run_part(|| snapshot.open(ctx, entry))? {
        Ok(view) => Ok(Ok(view)),
        Err(error) => Ok(Err(format!(
            "stream `{}` could not be opened: {error}",
            entry.path()
        ))),
    }
}

pub(crate) fn read_basic_file_info(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BasicFileInfo>, CodecError> {
    let Some(entry) = snapshot.stream(BASIC_FILE_INFO) else {
        return Ok(None);
    };
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_BASIC_FILE_INFO_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(RvtLossCode::BasicFileInfoUnreadable.note(reason));
            return Ok(None);
        }
    };
    match basic_file_info::parse(view) {
        Ok(info) => {
            let replaced = info
                .properties
                .iter()
                .filter(|(_, value)| value.contains(char::REPLACEMENT_CHARACTER))
                .count();
            if replaced != 0 {
                losses.push(RvtLossCode::BasicFileInfoUnreadable.note(format!(
                    "{replaced} `BasicFileInfo` value(s) are not valid UTF-16; each bad unit is replaced"
                )));
            } else if info.bad_utf16 {
                losses.push(
                    RvtLossCode::BasicFileInfoUnreadable.note(
                        "`BasicFileInfo` contains malformed UTF-16; each bad unit is replaced",
                    ),
                );
            }
            Ok(Some(info))
        }
        Err(error) => {
            losses.push(
                RvtLossCode::BasicFileInfoUnreadable
                    .note(format!("`BasicFileInfo` could not be parsed: {error:?}")),
            );
            Ok(None)
        }
    }
}

/// The container deviations, less the broken chains of the streams that
/// `given_up` reports.
pub(crate) fn deviation_losses<'s>(
    snapshot: &'s CompoundSnapshot<'_>,
    given_up: impl Fn(CompoundStreamId) -> bool + 's,
) -> impl Iterator<Item = LossNote> + 's {
    snapshot
        .deviation_notes(given_up)
        .map(|note| RvtLossCode::ContainerNoncanonical.note(note))
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let snapshot = open(ctx, root)?;
    let mut unread = Vec::new();
    let basic_info = read_basic_file_info(ctx, &snapshot, &mut unread)?;
    // `read_basic_file_info` reports the broken chain of its own stream.
    let reported = snapshot
        .stream(BASIC_FILE_INFO)
        .filter(|entry| entry.chain_error().is_some())
        .map(CompoundStreamEntry::id);
    let mut losses: Vec<LossNote> =
        deviation_losses(&snapshot, |id| Some(id) == reported).collect();
    losses.append(&mut unread);
    let kind = classify_kind(&snapshot, basic_info.as_ref());
    let mut declared = Vec::new();
    if let Some(info) = &basic_info {
        declared.push((
            cadmpeg_core::nonblank_const!("basic_file_info_version"),
            info.record_version.to_string(),
        ));
        if let Some(year) = &info.format_year {
            declared.push((
                cadmpeg_core::nonblank_const!("format_version"),
                year.clone(),
            ));
        }
    }
    Ok(ContainerSummary::new(
        dialect::layers(kind, declared),
        ContainerKind::Cfb,
        snapshot.container_entries(entry_role),
        losses,
        Vec::new(),
    ))
}

fn entry_role(entry: &CompoundEntry) -> ContainerRole {
    match entry {
        CompoundEntry::Storage(_) => ContainerRole::Storage,
        CompoundEntry::Stream(stream) => {
            let path = stream.path();
            if path.eq_ignore_ascii_case(BASIC_FILE_INFO)
                || path.eq_ignore_ascii_case(PROJECT_INFORMATION)
                || path.eq_ignore_ascii_case(PART_ATOM)
            {
                ContainerRole::Metadata
            } else if path.eq_ignore_ascii_case(TRANSMISSION_DATA) {
                ContainerRole::ExternalReferences
            } else if path.eq_ignore_ascii_case(REVIT_PREVIEW) {
                ContainerRole::PreviewImage
            } else if path.eq_ignore_ascii_case(CONTENTS)
                || path.starts_with(GLOBAL_PREFIX)
                || path.starts_with(FORMATS_PREFIX)
                || path.starts_with(PARTITIONS_PREFIX)
            {
                ContainerRole::ModelData
            } else {
                ContainerRole::Stream
            }
        }
    }
}

pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
