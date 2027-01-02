// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]
//! `IronCAD` compound directory access.

use cadmpeg_container::compound::ledger::{unopened, StreamLedger};
use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect;
use crate::frame::{self, Frame};
use crate::loss::IronCadLossCode;

pub(crate) const BREP_DATA: &str = "Brep Data";

pub(crate) const PUBLIC_ACCESS: &str = "Public Access";

pub(crate) const SHAPE_CONTENTS: &str = "Shape Contents";

pub(crate) const SHAPE_DATA: &str = "Shape Data";
pub(crate) const DOCUMENT_DATA: &str = "Document Data";

pub(crate) const IC_DRAWING: &str = "ICDrawing";
pub(crate) const DRAWING_DOCUMENT: &str = "DrawingDocument";
pub(crate) const DRAWING_DATA: &str = "Drawing Data";
pub(crate) const CONTENTS: &str = "Contents";
pub(crate) const SHEETS: &str = "Sheets";
pub(crate) const VIEWS: &str = "Views";

const SUMMARY_INFORMATION_STREAM: &str = "\u{5}SummaryInformation";
const DOCUMENT_SUMMARY_INFORMATION_STREAM: &str = "\u{5}DocumentSummaryInformation";
const PREVIEW_STREAM: &str = "Preview";
const SHARED_OBJECTS_STREAM: &str = "Shared Objects";

pub(crate) const SCENE_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52b,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

pub(crate) const DRAWING_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52c,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// The `IronCAD` compound document family detected in a CFB container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    Scene,
    Drawing,
}

fn path_matches_entry_or_prefix(path: &str, target: &str) -> bool {
    path.eq_ignore_ascii_case(target)
        || path
            .get(..target.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(target))
            && path.as_bytes().get(target.len()) == Some(&b'/')
}

fn scene_evidence(has: impl Fn(&str) -> bool, class: CompoundClassId) -> bool {
    class == SCENE_CLASS
        && has(SHAPE_DATA)
        && has(DOCUMENT_DATA)
        && (has(BREP_DATA) || has(SHAPE_CONTENTS))
}

fn has_drawing_companion(has: impl Fn(&str) -> bool, has_prefix: impl Fn(&str) -> bool) -> bool {
    has(CONTENTS)
        || has(DOCUMENT_DATA)
        || has(PREVIEW_STREAM)
        || has(SHARED_OBJECTS_STREAM)
        || has(SUMMARY_INFORMATION_STREAM)
        || has(DOCUMENT_SUMMARY_INFORMATION_STREAM)
        || has_prefix(SHEETS)
        || has_prefix(VIEWS)
}

fn drawing_evidence(
    has: impl Fn(&str) -> bool,
    has_prefix: impl Fn(&str) -> bool,
    class: CompoundClassId,
) -> bool {
    if has_prefix(IC_DRAWING) {
        return true;
    }
    if has_prefix(DRAWING_DOCUMENT) && has_drawing_companion(&has, &has_prefix) {
        return true;
    }
    if class == DRAWING_CLASS
        && (has(DRAWING_DATA)
            || has_prefix(DRAWING_DOCUMENT)
            || has_drawing_companion(&has, &has_prefix))
    {
        return true;
    }
    class == SCENE_CLASS
        && (has(DRAWING_DATA)
            || has_prefix(DRAWING_DOCUMENT)
            || (has(CONTENTS) && has(DOCUMENT_DATA)))
}

fn classify_kind(
    has: impl Fn(&str) -> bool,
    has_prefix: impl Fn(&str) -> bool,
    class: CompoundClassId,
) -> Option<DocumentKind> {
    if scene_evidence(&has, class) {
        Some(DocumentKind::Scene)
    } else if drawing_evidence(&has, &has_prefix, class) {
        Some(DocumentKind::Drawing)
    } else {
        None
    }
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
        CompoundPrefixProbe::DirectoryEvidence { paths, root_class }
            if classify_kind(
                |path| paths.has(path),
                |target| paths.any(|path| path_matches_entry_or_prefix(path, target)),
                root_class,
            )
            .is_some() =>
        {
            Confidence::High
        }
        _ => Confidence::No,
    })
}

pub(crate) fn open_classified<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<(CompoundSnapshot<'a>, DocumentKind), CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    let kind = classify_kind(
        |path| snapshot.entry(path).is_some(),
        |target| {
            snapshot
                .entries()
                .iter()
                .any(|entry| path_matches_entry_or_prefix(entry.path(), target))
        },
        snapshot.root_class(),
    )
    .ok_or_else(|| {
        CodecError::WrongFormat("IronCAD scene or drawing streams or root class are absent".into())
    })?;
    Ok((snapshot, kind))
}

#[cfg(test)]
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<CompoundSnapshot<'a>, CodecError> {
    open_classified(ctx, root).map(|(snapshot, _)| snapshot)
}

pub(crate) fn read<'a, T>(
    streams: &mut StreamLedger<'a>,
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    read: impl FnOnce(View<'a>) -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    let Some(entry) = snapshot.stream(name) else {
        return Ok(None);
    };
    let result = streams.read(
        ctx,
        snapshot,
        entry,
        |bytes| stream_part(entry, bytes),
        read,
    )?;
    Ok(result.ok())
}

pub(crate) fn reports<'a>(
    mut streams: StreamLedger<'a>,
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
) -> Result<(Vec<LossNote>, Vec<GivenUpPart>), CodecError> {
    streams.inventory_rest(snapshot, stream_part)?;
    let damaged = streams.damaged().collect::<Vec<_>>();
    let losses = snapshot
        .deviation_notes(|id| damaged.contains(&id))
        .map(|note| IronCadLossCode::ContainerNoncanonical.note(note))
        .collect();
    Ok((losses, streams.give_ups(ctx, true)?))
}

/// What the streams that the scene does not need cost: the losses, and the
/// streams that do not open.
#[derive(Default)]
pub(crate) struct Spare {
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

/// What `state` makes of the stream `name`, which the scene does not need, in
/// the budget that the scene leaves. A stream that does not open is given up,
/// and one that `state` refuses is charged with the reason. An absent, empty
/// or damaged stream is left to the stream inventory.
pub(crate) fn spare_stream<'a, T>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    spare: &mut Spare,
    state: impl FnOnce(View<'a>) -> Result<Result<T, String>, CodecError>,
) -> Result<Option<T>, CodecError> {
    spare_stream_for(ctx, snapshot, name, DocumentKind::Scene, spare, state)
}

pub(crate) fn spare_stream_for<'a, T>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    kind: DocumentKind,
    spare: &mut Spare,
    state: impl FnOnce(View<'a>) -> Result<Result<T, String>, CodecError>,
) -> Result<Option<T>, CodecError> {
    let Some(entry) = snapshot.stream(name) else {
        return Ok(None);
    };
    if entry.logical_size() == 0 || entry.chain_error().is_some() {
        return Ok(None);
    }
    let stream = match ctx.run_part(|| snapshot.open_part(ctx, entry))? {
        Ok(stream) => stream,
        Err(error) => {
            let outcome = unopened(snapshot, entry, |bytes| stream_part(entry, bytes), &error)?;
            spare.given_up.extend(outcome.give_up(ctx, false)?);
            return Ok(None);
        }
    };
    match state(stream)? {
        Ok(stated) => Ok(Some(stated)),
        Err(reason) => {
            spare.losses.push(pending_for(
                kind,
                entry,
                format_args!("is not decoded: {reason}"),
            ));
            Ok(None)
        }
    }
}

/// [`spare_stream`] for a stream that `state` reads in part: the rest of it is
/// charged also where `state` succeeds.
pub(crate) fn partial_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    spare: &mut Spare,
    state: impl FnOnce(View<'a>) -> Result<Result<(), String>, CodecError>,
) -> Result<(), CodecError> {
    partial_stream_for(ctx, snapshot, name, DocumentKind::Scene, spare, state)
}

pub(crate) fn partial_stream_for<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    kind: DocumentKind,
    spare: &mut Spare,
    state: impl FnOnce(View<'a>) -> Result<Result<(), String>, CodecError>,
) -> Result<(), CodecError> {
    let stated = spare_stream_for(ctx, snapshot, name, kind, spare, state)?;
    if let Some(entry) = snapshot.stream(name).filter(|_| stated.is_some()) {
        spare
            .losses
            .push(pending_for(kind, entry, format_args!("is decoded in part")));
    }
    Ok(())
}

/// The loss that says the `state` of the stream `entry`.
pub(crate) fn pending(entry: &CompoundStreamEntry, state: std::fmt::Arguments<'_>) -> LossNote {
    pending_for(DocumentKind::Scene, entry, state)
}

/// The loss that says the `state` of the drawing stream `entry`.
pub(crate) fn drawing_pending(
    entry: &CompoundStreamEntry,
    state: std::fmt::Arguments<'_>,
) -> LossNote {
    pending_for(DocumentKind::Drawing, entry, state)
}

fn pending_for(
    kind: DocumentKind,
    entry: &CompoundStreamEntry,
    state: std::fmt::Arguments<'_>,
) -> LossNote {
    let code = match kind {
        DocumentKind::Scene => IronCadLossCode::SceneStreamsPending,
        DocumentKind::Drawing => IronCadLossCode::DrawingStreamsPending,
    };
    code.note(format!(
        "stream `{}` of {} bytes {state}",
        entry.path(),
        entry.logical_size()
    ))
}

/// The payload of the framed spare stream `stream`, or the reason that it does
/// not read.
pub(crate) fn unframed<'a>(
    ctx: &DecodeContext<'a>,
    stream: View<'a>,
) -> Result<Result<Frame<'a>, String>, CodecError> {
    Ok(ctx
        .run_part(|| frame::payload(ctx, stream))?
        .map_err(|error| format!("the frame does not read ({error})")))
}

/// The reason that `limit` keeps `what` of a spare stream out of the model.
pub(crate) fn unheld(limit: &ResourceLimit, what: &str) -> String {
    format!(
        "the {} budget left by the scene cannot hold {what}",
        limit.dimension.as_str()
    )
}

/// Admits `(key, value)` pairs into `attributes` under the remaining optional
/// retained-byte budget left by the scene.
pub(crate) fn admit_source_attributes(
    ctx: &DecodeContext<'_>,
    attributes: &mut std::collections::BTreeMap<NonBlankString, String>,
    entries: &[(&'static str, String)],
    purpose: &'static str,
    what: &'static str,
) -> Result<(), String> {
    let mut bytes = 0_u64;
    for (key, value) in entries {
        bytes = bytes
            .checked_add(u64_from_index(key.len()))
            .and_then(|total| total.checked_add(u64_from_index(value.len())))
            .ok_or_else(|| format!("the byte length of {what} overflows"))?;
    }
    if let Err(limit) = ctx.admit_optional(bytes, 0, purpose) {
        return Err(unheld(&limit, what));
    }
    for (key, value) in entries {
        if let Some(name) = NonBlankString::new(*key) {
            attributes.insert(name, value.clone());
        }
    }
    Ok(())
}

fn stream_part<'a>(entry: &CompoundStreamEntry, bytes: &'a [u8]) -> Part<'a> {
    let path = entry.path();
    let namespace = cadmpeg_ir::stream_name!("ironcad:");
    let part = cadmpeg_container::compound::ledger::stream_part("ironcad", namespace, entry, bytes);
    if path.eq_ignore_ascii_case(DOCUMENT_DATA) {
        part.costing("the root definition states no units")
    } else if path.eq_ignore_ascii_case(PUBLIC_ACCESS) {
        part.costing("bodies stay in their part frames")
    } else {
        part
    }
}

pub(crate) fn direct_child_after<'a>(path: &'a str, segment: &str) -> Option<&'a str> {
    let mut parts = path.split('/');
    while let Some(part) = parts.next() {
        if part.eq_ignore_ascii_case(segment) {
            return parts.next();
        }
    }
    None
}

fn drawing_summary_notes(snapshot: &CompoundSnapshot<'_>) -> Vec<String> {
    let mut notes = vec!["IronCAD 2D drawing container (.icd)".to_owned()];
    let mut markers = Vec::new();
    for marker in [
        IC_DRAWING,
        DRAWING_DOCUMENT,
        DRAWING_DATA,
        CONTENTS,
        DOCUMENT_DATA,
        SHEETS,
        VIEWS,
        PREVIEW_STREAM,
        SHARED_OBJECTS_STREAM,
    ] {
        if snapshot.entry(marker).is_some() {
            markers.push(marker);
        }
    }
    if !markers.is_empty() {
        notes.push(format!("drawing container entries: {}", markers.join(", ")));
    }
    let mut sheets: Vec<String> = Vec::new();
    let mut views: Vec<String> = Vec::new();
    for entry in snapshot.entries() {
        let path = entry.path();
        if let Some(child) = direct_child_after(path, SHEETS) {
            if !sheets.iter().any(|item| item.eq_ignore_ascii_case(child)) {
                sheets.push(child.to_owned());
            }
        }
        if let Some(child) = direct_child_after(path, VIEWS) {
            if !views.iter().any(|item| item.eq_ignore_ascii_case(child)) {
                views.push(child.to_owned());
            }
        }
    }
    if !sheets.is_empty() || !views.is_empty() {
        notes.push(format!(
            "directory metadata: {} sheet(s), {} view(s)",
            sheets.len(),
            views.len()
        ));
    }
    notes
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let (snapshot, kind) = open_classified(ctx, root)?;
    let (mut losses, parts) = reports(StreamLedger::default(), ctx, &snapshot)?;
    losses.extend(parts.iter().map(GivenUpPart::loss));
    let (layers, notes) = match kind {
        DocumentKind::Scene => (dialect::layers(), Vec::new()),
        DocumentKind::Drawing => (dialect::drawing_layers(), drawing_summary_notes(&snapshot)),
    };
    Ok(ContainerSummary::new(
        layers,
        ContainerKind::Cfb,
        snapshot.container_entries(|entry| match entry {
            CompoundEntry::Storage(_) => ContainerRole::Storage,
            CompoundEntry::Stream(_) => ContainerRole::Stream,
        }),
        losses,
        notes,
    ))
}
