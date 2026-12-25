// SPDX-License-Identifier: Apache-2.0
//! `IronCAD` compound directory access.

use cadmpeg_container::compound::ledger::StreamLedger;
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
use crate::loss::IronCadLossCode;

/// Stream that holds the kernel record tree.
pub(crate) const BREP_DATA: &str = "Brep Data";

/// The stream that holds the part and assembly records.
pub(crate) const PUBLIC_ACCESS: &str = "Public Access";

/// The stream that holds the scene objects.
pub(crate) const SHAPE_CONTENTS: &str = "Shape Contents";

/// Root streams that identify a scene, with [`BREP_DATA`].
const SHAPE_DATA: &str = "Shape Data";
pub(crate) const DOCUMENT_DATA: &str = "Document Data";

/// Root storage class of a scene.
pub(crate) const SCENE_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52b,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// Whether a directory is that of a scene; `has` states whether it holds a
/// path.
fn evidence(has: impl Fn(&str) -> bool, class: CompoundClassId) -> bool {
    class == SCENE_CLASS && has(BREP_DATA) && has(SHAPE_DATA) && has(DOCUMENT_DATA)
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
    if !evidence(
        |path| {
            snapshot
                .entries()
                .iter()
                .any(|entry| entry.path().eq_ignore_ascii_case(path))
        },
        snapshot.root_class(),
    ) {
        return Err(CodecError::WrongFormat(
            "IronCAD scene streams or root class are absent".into(),
        ));
    }
    Ok(snapshot)
}

/// Reads the root stream `name`. `None` for a stream that is absent or given up.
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

/// Lists the streams that no reader took. States the deviations of the
/// container and the streams given up.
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

/// What `state` makes of the stream `name`, which the scene does not need, in
/// the budget that the scene leaves. A stream that does not open and one that
/// `state` refuses are charged with the reason. An absent, empty or damaged
/// stream is left to the stream inventory.
pub(crate) fn spare_stream<'a, T>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    name: &str,
    losses: &mut Vec<LossNote>,
    state: impl FnOnce(View<'a>) -> Result<Result<T, String>, CodecError>,
) -> Result<Option<T>, CodecError> {
    let Some(entry) = snapshot.stream(name) else {
        return Ok(None);
    };
    let length = entry.logical_size();
    if length == 0 || entry.chain_error().is_some() {
        return Ok(None);
    }
    let stated = match ctx.run_part(|| snapshot.open_part(ctx, entry))? {
        Ok(stream) => state(stream)?,
        Err(error) => Err(format!("the stream does not open ({error})")),
    };
    match stated {
        Ok(stated) => Ok(Some(stated)),
        Err(reason) => {
            losses.push(IronCadLossCode::SceneStreamsPending.note(format!(
                "stream `{name}` of {length} bytes is not decoded: {reason}"
            )));
            Ok(None)
        }
    }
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
