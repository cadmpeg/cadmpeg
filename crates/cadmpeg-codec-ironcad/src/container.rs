// SPDX-License-Identifier: Apache-2.0
//! `IronCAD` compound directory access.

use cadmpeg_container::compound::ledger::{unopened, StreamLedger};
use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, ResourceLimit, View};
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

pub(crate) const SCENE_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52b,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

fn evidence(has: impl Fn(&str) -> bool, class: CompoundClassId) -> bool {
    class == SCENE_CLASS
        && has(SHAPE_DATA)
        && has(DOCUMENT_DATA)
        && (has(BREP_DATA) || has(SHAPE_CONTENTS))
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
        CompoundPrefixProbe::DirectoryEvidence { paths, root_class }
            if evidence(|path| paths.has(path), root_class) =>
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
    if !evidence(|path| snapshot.entry(path).is_some(), snapshot.root_class()) {
        return Err(CodecError::WrongFormat(
            "IronCAD scene streams or root class are absent".into(),
        ));
    }
    Ok(snapshot)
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
            spare
                .losses
                .push(pending(entry, format_args!("is not decoded: {reason}")));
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
    let stated = spare_stream(ctx, snapshot, name, spare, state)?;
    if let Some(entry) = snapshot.stream(name).filter(|_| stated.is_some()) {
        spare
            .losses
            .push(pending(entry, format_args!("is decoded in part")));
    }
    Ok(())
}

/// The loss that says the `state` of the stream `entry`.
pub(crate) fn pending(entry: &CompoundStreamEntry, state: std::fmt::Arguments<'_>) -> LossNote {
    IronCadLossCode::SceneStreamsPending.note(format!(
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

fn stream_part<'a>(entry: &CompoundStreamEntry, bytes: &'a [u8]) -> Part<'a> {
    let path = entry.path();
    let part = Part::at("ironcad", "stream", 0, bytes, [ArenaClass::Model])
        .named(path)
        .in_stream(cadmpeg_ir::stream_name!("ironcad:").with_suffix(path))
        .digest_only();
    if path.eq_ignore_ascii_case(DOCUMENT_DATA) {
        part.costing("the root definition states no units")
    } else if path.eq_ignore_ascii_case(PUBLIC_ACCESS) {
        part.costing("bodies stay in their part frames")
    } else {
        part
    }
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let snapshot = open(ctx, root)?;
    let (mut losses, parts) = reports(StreamLedger::default(), ctx, &snapshot)?;
    losses.extend(parts.iter().map(GivenUpPart::loss));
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
