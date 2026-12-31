// SPDX-License-Identifier: Apache-2.0
//! `.ol` geometry members (§4): the header, the stream directory, the
//! preamble block, and the streams the decoder reads.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attributes;
mod edges;
mod surface;

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};

use crate::layout::{ol_directory_entry as entry, ol_header, ol_preamble_block as preamble, token};
use crate::loss::{LossTally, PvzLossCode};
use crate::read::{at, record};
pub(crate) use attributes::{Appearance, AppearanceTable, AppearanceTailSummary};
pub(crate) use surface::{Mesh, SurfaceScopeSummary};

const SIGNATURE_LEN: usize = 10;
const DIRECTORY_COUNT_LEN: u64 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Generation {
    Ol08,
    Ol09,
}

impl Generation {
    const ALL: [Self; 2] = [Self::Ol08, Self::Ol09];

    pub(crate) const fn signature(self) -> &'static str {
        match self {
            Self::Ol08 => "DIV-OL08BL",
            Self::Ol09 => "DIV-OL09BL",
        }
    }
}

pub(crate) fn generation(member: View<'_>) -> Option<Generation> {
    let mut cursor = member;
    let leading = cursor.array::<SIGNATURE_LEN>()?;
    Generation::ALL
        .into_iter()
        .find(|generation| generation.signature().as_bytes() == leading)
}

struct Container<'a> {
    /// Whether the 19-byte preamble block precedes the first stream (§4.3).
    preamble: bool,
    streams: Vec<(u32, View<'a>)>,
}

impl<'a> Container<'a> {
    /// Reads the header, the directory, and the preamble block (§4.1–§4.3).
    fn open(ctx: &DecodeContext<'_>, member: View<'a>) -> Result<Self, CodecError> {
        if generation(member).is_none() {
            return Err(CodecError::NotImplemented(
                "geometry member opens with no known DIV-OL signature".to_owned(),
            ));
        }
        let mut view = member;
        let header = record(&mut view, ol_header::LEN)?;
        let version = at(header, ol_header::VERSION)?.req_u32_le()?;
        if version != ol_header::VERSION_VALUE {
            return Err(CodecError::NotImplemented(format!(
                "geometry member states version {version}, not {}",
                ol_header::VERSION_VALUE
            )));
        }
        let directory_length = at(header, ol_header::DIRECTORY_LENGTH)?.req_u32_le()?;
        let declared = at(header, ol_header::ENTRY_COUNT)?.req_u32_le()?;
        let entry_len = u64_from_index(entry::LEN);
        if Some(u64::from(directory_length))
            != u64::from(declared)
                .checked_mul(entry_len)
                .and_then(|len| len.checked_add(DIRECTORY_COUNT_LEN))
        {
            return Err(CodecError::malformed(format_args!(
                "geometry directory length {directory_length} does not fit {declared} entries"
            )));
        }
        let count = view
            .counted(u64::from(declared), entry::LEN)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "geometry member declares {declared} directory entries in {} bytes",
                    view.remaining()
                ))
            })?;
        let mut entries = ctx.alloc_filled_bounded(count, (0, 0), "PVZ geometry directory")?;
        for slot in &mut entries {
            let row = record(&mut view, entry::LEN)?;
            let id = at(row, entry::STREAM_ID)?.req_u32_le()?;
            let offset = index_from_u32(at(row, entry::OFFSET)?.req_u32_le()?);
            *slot = (id, offset);
        }
        let Some(&(sentinel, end)) = entries.last() else {
            return Err(CodecError::malformed(
                "geometry directory has no end sentinel",
            ));
        };
        let length = member.window().len();
        if sentinel != token::STREAM_END_SENTINEL || end != length {
            return Err(CodecError::malformed(format_args!(
                "geometry directory ends with stream {sentinel:#010x} at offset {end}, not the \
                 end sentinel at the member length {length}"
            )));
        }
        let directory_end = view.read_len();
        let first = entries.first().map_or(end, |(_, offset)| *offset);
        let has_preamble = first.checked_sub(directory_end) == Some(preamble::LEN);
        if has_preamble {
            let block = record(&mut view, preamble::LEN)?;
            let tag = at(block, preamble::TAG)?.req_u32_le()?;
            let reserved =
                at(block, preamble::RESERVED)?.req_take(preamble::RESERVED_VALUE.len())?;
            if tag != preamble::TAG_VALUE || reserved != preamble::RESERVED_VALUE {
                return Err(CodecError::malformed(format_args!(
                    "geometry preamble block at offset {directory_end} has tag {tag:#010x}"
                )));
            }
        } else if first != directory_end {
            return Err(CodecError::malformed(format_args!(
                "first geometry stream starts at offset {first}, not at the directory end \
                 {directory_end}"
            )));
        }
        let mut streams = Vec::with_capacity(entries.len());
        let sentinel_index = entries
            .len()
            .checked_sub(1)
            .ok_or_else(|| CodecError::malformed("geometry directory has no end sentinel"))?;
        for (index, pair) in entries.windows(2).enumerate() {
            let ((id, start), (next_id, stop)) = (pair[0], pair[1]);
            let next_index = index
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("geometry directory index overflows"))?;
            if next_index < sentinel_index && next_id <= id {
                return Err(CodecError::malformed(format_args!(
                    "geometry directory lists stream {next_id:#010x} after {id:#010x}"
                )));
            }
            let payload = member
                .start()
                .checked_add(start)
                .zip(member.start().checked_add(stop))
                .and_then(|(start, stop)| member.child(start, stop))
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "geometry stream {id:#010x} spans offsets {start}..{stop}"
                    ))
                })?;
            streams.push((id, payload));
        }
        Ok(Self {
            preamble: has_preamble,
            streams,
        })
    }

    fn stream(&self, id: u32) -> Option<View<'a>> {
        self.streams
            .iter()
            .find(|(stream, _)| *stream == id)
            .map(|(_, payload)| *payload)
    }
}

/// The stored exact-geometry stream of one member (§8.1).
pub(crate) struct StoredExactStream<'m> {
    /// `0x01000003` (`f32` scalars) or `0x01000004` (`f64` scalars).
    pub(crate) stream_id: u32,
    pub(crate) stored: View<'m>,
}

pub(crate) fn stored_exact_streams<'m>(
    ctx: &DecodeContext<'_>,
    member: View<'m>,
) -> Result<Vec<StoredExactStream<'m>>, CodecError> {
    let container = Container::open(ctx, member)?;
    Ok(container
        .streams
        .iter()
        .filter(|(id, _)| is_exact(*id))
        .map(|&(stream_id, stored)| StoredExactStream { stream_id, stored })
        .collect())
}

pub(crate) fn stream_part<'m>(
    name: &str,
    member: View<'_>,
    stored: View<'m>,
) -> Result<Part<'m>, CodecError> {
    let offset = stored.start().checked_sub(member.start()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "geometry stream offset {} precedes member start {}",
            stored.start(),
            member.start()
        ))
    })?;
    Ok(Part::at(
        "pvz",
        "ol-stream",
        u64_from_index(offset),
        stored.window(),
        [ArenaClass::Model],
    )
    .in_stream(crate::ids::member_stream_name(name)))
}

fn is_exact(id: u32) -> bool {
    id == token::STREAM_EXACT_F32 || id == token::STREAM_EXACT_F64
}

#[derive(Debug)]
pub(crate) struct MemberGeometry {
    pub(crate) appearances: AppearanceTable,
    pub(crate) meshes: Vec<Mesh>,
    pub(crate) has_exact: bool,
    pub(crate) residue: MemberResidue,
    pub(crate) given_up: Vec<GivenUpPart>,
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    name: &str,
    member: View<'_>,
) -> Result<MemberGeometry, CodecError> {
    let container = Container::open(ctx, member)?;
    let mut given_up = Vec::new();
    let mut residue = MemberResidue::default();
    residue.tally.add(
        PvzLossCode::GeometryPreambleUndecoded,
        usize::from(container.preamble),
    );
    for (id, _) in &container.streams {
        let known = [
            token::STREAM_ATTRIBUTES,
            token::STREAM_SURFACE_TESSELLATION,
            token::STREAM_EDGE_TESSELLATION,
        ]
        .contains(id)
            || is_exact(*id);
        if !known {
            residue.unknown_streams.push(*id);
        }
    }
    let appearances = match container.stream(token::STREAM_ATTRIBUTES) {
        Some(stored) => read_stream(
            ctx,
            stream_part(name, member, stored)?,
            stored,
            (&mut residue, &mut given_up),
            (token::STREAM_ATTRIBUTES, "attribute"),
            |stream, local| attributes::read(ctx, stream, token::STREAM_ATTRIBUTES, local),
        )?
        .unwrap_or_default(),
        None => {
            residue
                .failed_streams
                .push("the attribute stream is absent".to_owned());
            AppearanceTable::default()
        }
    };
    let meshes = match container.stream(token::STREAM_SURFACE_TESSELLATION) {
        Some(stored) => read_stream(
            ctx,
            stream_part(name, member, stored)?,
            stored,
            (&mut residue, &mut given_up),
            (token::STREAM_SURFACE_TESSELLATION, "surface tessellation"),
            |stream, local| {
                surface::read(
                    stream,
                    token::STREAM_SURFACE_TESSELLATION,
                    &appearances,
                    local,
                )
            },
        )?
        .unwrap_or_default(),
        None => Vec::new(),
    };
    if let Some(stored) = container.stream(token::STREAM_EDGE_TESSELLATION) {
        let polylines = read_stream(
            ctx,
            stream_part(name, member, stored)?,
            stored,
            (&mut residue, &mut given_up),
            (token::STREAM_EDGE_TESSELLATION, "edge tessellation"),
            |stream, local| edges::read(ctx, stream, token::STREAM_EDGE_TESSELLATION, local),
        )?;
        for polyline in polylines.into_iter().flatten() {
            add_count(&mut residue.edge_polylines, 1)?;
            add_count(&mut residue.edge_points, polyline.points.len())?;
            add_count(&mut residue.edge_segments, polyline.segments.len())?;
        }
    }
    Ok(MemberGeometry {
        appearances,
        meshes,
        has_exact: container.streams.iter().any(|(id, _)| is_exact(*id)),
        residue,
        given_up,
    })
}

fn read_stream<T>(
    ctx: &DecodeContext<'_>,
    part: Part<'_>,
    stored: View<'_>,
    (residue, given_up): (&mut MemberResidue, &mut Vec<GivenUpPart>),
    (id, label): (u32, &str),
    read: impl FnOnce(View<'_>, &mut MemberResidue) -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    let mut local = MemberResidue::default();
    let value = ctx.decode_part(part, Cause::Unreadable, given_up, || {
        cadmpeg_container::compression::inflate_gzip_member(ctx, stored)
            .and_then(|stream| read(stream, &mut local))
            .map_err(|error| match error {
                error @ (CodecError::Io(_) | CodecError::ResourceLimit(_)) => error,
                error => Cause::Unreadable.of(&error).error(format!(
                    "the {label} stream {id:#010x} was not decoded: {error}"
                )),
            })
    })?;
    if value.is_some() {
        residue.merge(&local)?;
    }
    Ok(value)
}

pub(super) fn add_count(target: &mut usize, delta: usize) -> Result<(), CodecError> {
    *target = target
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed("PVZ geometry counter overflows"))?;
    Ok(())
}

#[derive(Debug, Default)]
pub(crate) struct StreamTally(BTreeMap<u32, usize>);

impl StreamTally {
    pub(crate) fn count(&mut self, tag: u32) -> Result<(), CodecError> {
        add_count(self.0.entry(tag).or_default(), 1)
    }

    fn absorb(&mut self, other: &Self) -> Result<(), CodecError> {
        for (tag, count) in &other.0 {
            add_count(self.0.entry(*tag).or_default(), *count)?;
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn describe(&self) -> String {
        self.0
            .iter()
            .map(|(tag, count)| format!("{tag:#x} x{count}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UnreadReference {
    pub(crate) entry: usize,
    pub(crate) offset: usize,
    pub(crate) reason: String,
}

#[derive(Debug, Default)]
pub(crate) struct MemberResidue {
    pub(crate) attribute_records: StreamTally,
    pub(crate) appearance_tail: AppearanceTailSummary,
    pub(crate) surface_records: StreamTally,
    pub(crate) surface_scope: SurfaceScopeSummary,
    pub(crate) edge_records: StreamTally,
    pub(crate) appearance_orphan_values: usize,
    pub(crate) appearance_redefinitions: usize,
    pub(crate) appearance_unresolved: usize,
    pub(crate) tally: LossTally,
    pub(crate) unread_references: Vec<UnreadReference>,
    pub(crate) edge_index_tables: usize,
    edge_polylines: usize,
    edge_points: usize,
    edge_segments: usize,
    unknown_streams: Vec<u32>,
    failed_streams: Vec<String>,
}

impl MemberResidue {
    fn merge(&mut self, other: &Self) -> Result<(), CodecError> {
        self.attribute_records.absorb(&other.attribute_records)?;
        self.appearance_tail.absorb(&other.appearance_tail)?;
        self.surface_records.absorb(&other.surface_records)?;
        self.surface_scope.absorb(&other.surface_scope)?;
        self.edge_records.absorb(&other.edge_records)?;
        add_count(
            &mut self.appearance_orphan_values,
            other.appearance_orphan_values,
        )?;
        add_count(
            &mut self.appearance_redefinitions,
            other.appearance_redefinitions,
        )?;
        add_count(&mut self.appearance_unresolved, other.appearance_unresolved)?;
        self.tally.merge(&other.tally);
        self.unread_references
            .extend(other.unread_references.iter().cloned());
        add_count(&mut self.edge_index_tables, other.edge_index_tables)?;
        add_count(&mut self.edge_polylines, other.edge_polylines)?;
        add_count(&mut self.edge_points, other.edge_points)?;
        add_count(&mut self.edge_segments, other.edge_segments)?;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct PackageResidue {
    total: MemberResidue,
    failures: Vec<(String, String)>,
    unknown_streams: Vec<(String, Vec<u32>)>,
    unread_references: Vec<(String, UnreadReference)>,
}

impl PackageResidue {
    pub(crate) fn absorb(&mut self, name: &str, residue: &MemberResidue) -> Result<(), CodecError> {
        self.total.merge(residue)?;
        for reason in &residue.failed_streams {
            self.failures.push((name.to_owned(), reason.clone()));
        }
        self.unread_references.extend(
            residue
                .unread_references
                .iter()
                .map(|reference| (name.to_owned(), reference.clone())),
        );
        if !residue.unknown_streams.is_empty() {
            self.unknown_streams
                .push((name.to_owned(), residue.unknown_streams.clone()));
        }
        Ok(())
    }

    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let total = &self.total;
        let mut losses = Vec::new();
        for (member, reason) in &self.failures {
            losses.push(
                PvzLossCode::GeometryStreamUndecoded
                    .note(format!("geometry member {member:?}: {reason}")),
            );
        }
        for (member, ids) in &self.unknown_streams {
            let ids = ids
                .iter()
                .map(|id| format!("{id:#010x}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(PvzLossCode::GeometryStreamUndecoded.note(format!(
                "geometry member {member:?} carries streams of undefined identity {ids} (PVZ-28)"
            )));
        }
        if !total.attribute_records.is_empty() {
            losses.push(PvzLossCode::AttributeRecordsUndecoded.note(format!(
                "attribute-stream records outside the appearance records were not transferred: \
                 {} (feature identifiers, layers, and per-face attributes; PVZ-13)",
                total.attribute_records.describe()
            )));
        }
        losses.extend(self.unread_references.iter().map(|(member, reference)| {
            GivenUpRecord::new(
                crate::ids::appearance_reference(member, reference.entry),
                Cause::Unreadable,
                format_args!(
                    "geometry member {member:?}: appearance table entry {} at offset {} does not \
                     read: {}",
                    reference.entry, reference.offset, reference.reason
                ),
            )
            .costing("the patches that name the entry have no appearance")
            .loss()
        }));
        if total.appearance_orphan_values > 0
            || total.appearance_redefinitions > 0
            || total.appearance_unresolved > 0
        {
            losses.push(PvzLossCode::AttributeAppearanceUnresolved.note(format!(
                "{} appearance values without a following reference, {} repeated definitions \
                 of one base index, and {} patch appearances with no defined appearance were \
                 not transferred",
                total.appearance_orphan_values,
                total.appearance_redefinitions,
                total.appearance_unresolved
            )));
        }
        if !total.surface_records.is_empty() {
            let scope_note = if total.surface_scope.is_empty() {
                String::new()
            } else {
                format!("; {}", total.surface_scope.describe())
            };
            losses.push(PvzLossCode::TessellationRecordsUndecoded.note(format!(
                "surface-tessellation records outside the patch, vertex, and triangle records \
                 were not transferred: {} (PVZ-15){scope_note}",
                total.surface_records.describe()
            )));
        }
        if total.edge_polylines > 0 || total.edge_index_tables > 0 || !total.edge_records.is_empty()
        {
            losses.push(PvzLossCode::TessellationEdgesNotTransferred.note(format!(
                "edge tessellation was decoded but not transferred: {} edge polylines with {} \
                 points and {} segments, {} edge index tables, and other records {}; the model \
                 carries no edge display polylines (PVZ-16)",
                total.edge_polylines,
                total.edge_points,
                total.edge_segments,
                total.edge_index_tables,
                if total.edge_records.is_empty() {
                    "none".to_owned()
                } else {
                    total.edge_records.describe()
                }
            )));
        }
        let tail_kind = PvzLossCode::AttributeAppearanceTail.kind();
        losses.extend(total.tally.notes("").map(|mut note| {
            if note.code == tail_kind && total.appearance_tail.total > 0 {
                note.message = format!("{}; {}", note.message, total.appearance_tail.describe());
            }
            note
        }));
        losses
    }
}

#[cfg(test)]
mod tests;
