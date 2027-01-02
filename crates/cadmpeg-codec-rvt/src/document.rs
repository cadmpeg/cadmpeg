// SPDX-License-Identifier: Apache-2.0
//! Shared Revit document loader: opens schema, global tables, ES catalog,
//! release profile, current-copy routing index, embedded family table, and
//! streams element records lazily into domain accumulators via
//! [`DispatchTable`] and channel-103 geometry into `ir`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::CadIr;

use crate::basic_file_info::BasicFileInfo;
use crate::building::BuildingModel;
use crate::container::{read_bounded_stream, PARTITIONS_PREFIX};
use crate::dispatch::{DispatchTable, ElementSink};
use crate::elem_table::{
    parse_elem_table, parse_history, parse_increment_table, ElemTable, IncrementRow,
};
use crate::embedded::{key_in_content_documents, EmbeddedFamilyInfo};
use crate::es_catalog::decode_catalog;
use crate::family::FamilyCollector;
use crate::geometry::{self, ElementGeometry, GeometryStats};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::model::{ElementSummary, RvtModel};
use crate::pages::{
    inflate_stream_view, strip_pages_ctx, MAX_PARTITION_STORED_BYTES,
    MAX_SINGLE_STREAM_STORED_BYTES,
};
use crate::params;
use crate::partitions::{group_records, walk_partition_prepared, CurrentCopyIndex};
use crate::reader::{decode_graph, EsCatalog, GraphLimits, ObjectGraph, ReadError};
use crate::release::elem_table_compat::validate_elem_table;
use crate::release::streams::{
    parse_content_documents, parse_history_header, parse_partition_table, ContentDocumentsMetadata,
    HistoryHeaderMetadata, PartitionTableMetadata,
};
use crate::release::{ReleaseEra, ReleaseProfile};
use crate::schema::{self, Schema};
use crate::structure::{PlacementData, WorksetRecord};
use crate::views::{self, ViewsData};

const FORMATS_LATEST: &str = "Formats/Latest";
const GLOBAL_HISTORY: &str = "Global/History";
const GLOBAL_ELEM_TABLE: &str = "Global/ElemTable";
const GLOBAL_PARTITION_TABLE: &str = "Global/PartitionTable";
const GLOBAL_INCREMENT_TABLE: &str = "Global/DocumentIncrementTable";
const GLOBAL_LATEST: &str = "Global/Latest";
const GLOBAL_CONTENT_DOCS: &str = "Global/ContentDocuments";

const ELEMENT_CHANNEL: u64 = 102;
const GEOMETRY_CHANNEL: u64 = 103;

struct StashedGroup {
    part_idx: u32,
    data: Vec<u8>,
    records: Vec<crate::partitions::FramedRecord>,
}

/// Complete decoded outputs accumulated from one Revit document.
pub(crate) struct DocumentOutputs {
    pub(crate) model: RvtModel,
    pub(crate) placement: PlacementData,
    pub(crate) building: BuildingModel,
    pub(crate) views: ViewsData,
    pub(crate) families: FamilyCollector,
    pub(crate) settings_omitted: BTreeMap<String, usize>,
    pub(crate) elem_geoms: BTreeMap<u64, ElementGeometry>,
    pub(crate) geom_stats: GeometryStats,
}

/// Opened Revit database tables shared by every decode pass.
pub(crate) struct RevitDocument {
    pub(crate) release_year: Option<u32>,
    pub(crate) release_profile: ReleaseProfile,
    pub(crate) schema: Schema,
    pub(crate) es_catalog: EsCatalog,
    pub(crate) elem_table: ElemTable,
    pub(crate) increments: Vec<IncrementRow>,
    pub(crate) history_meta: Option<HistoryHeaderMetadata>,
    pub(crate) partition_table_meta: Option<PartitionTableMetadata>,
    pub(crate) content_docs_meta: Option<ContentDocumentsMetadata>,
    pub(crate) content_documents: Vec<u8>,
    pub(crate) partition_names: Vec<(u32, String)>,
    pub(crate) copies: CurrentCopyIndex,
    pub(crate) embedded_keys: BTreeSet<[u8; 16]>,
}

/// Output sinks mutated while walking document partitions.
pub(crate) struct ReadSink<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) given_up: &'a mut Vec<GivenUpPart>,
}

impl RevitDocument {
    /// Opens `Formats/Latest`, `Global/*`, and derives the schema-based
    /// release profile without retaining element graphs or inflated partitions.
    pub(crate) fn open(
        ctx: &DecodeContext<'_>,
        snapshot: &CompoundSnapshot<'_>,
        basic_info: Option<&BasicFileInfo>,
        release_year: Option<u32>,
        losses: &mut Vec<LossNote>,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<Option<Self>, CodecError> {
        let Some(schema_entry) = snapshot.stream(FORMATS_LATEST) else {
            return Ok(None);
        };
        let schema_view =
            match read_bounded_stream(ctx, snapshot, schema_entry, MAX_SINGLE_STREAM_STORED_BYTES)?
            {
                Ok(v) => v,
                Err(reason) => {
                    losses.push(RvtLossCode::SchemaUnreadable.note(reason));
                    return Ok(None);
                }
            };
        let schema_bytes =
            match ctx.run_part(|| inflate_stream_view(ctx, FORMATS_LATEST, schema_view, 0))? {
                Ok(Ok((_, member, _))) => {
                    if !member.trailer_ok() {
                        losses.push(RvtLossCode::MemberChecksumMismatch.note(format!(
                            "`{FORMATS_LATEST}` gzip trailer mismatch (crc_ok={}, isize_ok={})",
                            member.crc_ok, member.isize_ok
                        )));
                    }
                    member.data
                }
                Ok(Err(err)) => {
                    losses.push(
                        RvtLossCode::SchemaUnreadable
                            .note(format!("`{FORMATS_LATEST}` inflate failed: {err:?}")),
                    );
                    return Ok(None);
                }
                Err(error) => {
                    let reason = error.to_string();
                    let part = Part::new("rvt", "stream", schema_view, [ArenaClass::Model])
                        .named(FORMATS_LATEST)
                        .digest_only();
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    losses.push(
                        RvtLossCode::SchemaUnreadable
                            .note(format!("`{FORMATS_LATEST}` inflate failed: {reason}")),
                    );
                    return Ok(None);
                }
            };
        let schema = match ctx.run_part(|| schema::parse(Some(ctx), &schema_bytes))? {
            Ok(Ok(s)) => s,
            Ok(Err(err)) => {
                losses.push(
                    RvtLossCode::SchemaUnreadable
                        .note(format!("`{FORMATS_LATEST}` schema parse failed: {err}")),
                );
                return Ok(None);
            }
            Err(error) => {
                let reason = error.to_string();
                let part = Part::new("rvt", "stream", schema_view, [ArenaClass::Model])
                    .named(FORMATS_LATEST)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    RvtLossCode::SchemaUnreadable
                        .note(format!("`{FORMATS_LATEST}` schema parse failed: {reason}")),
                );
                return Ok(None);
            }
        };

        let history_bytes = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_HISTORY,
            losses,
            given_up,
            RvtLossCode::HistoryUnreadable,
        )?;
        let history_meta =
            history_bytes
                .as_deref()
                .and_then(|bytes| match parse_history_header(bytes) {
                    Ok(meta) => {
                        if !meta.counts_agree {
                            losses.push(RvtLossCode::HistoryUnreadable.note(
                                "`Global/History` header episode count disagrees with list count",
                            ));
                        }
                        Some(meta)
                    }
                    Err(err) => {
                        losses.push(RvtLossCode::HistoryUnreadable.note(err));
                        None
                    }
                });
        let episodes = if let Some(bytes) = history_bytes {
            match ctx.run_part(|| parse_history(Some(ctx), &bytes, &schema, false))? {
                Ok(Ok(eps)) => eps,
                Ok(Err(err)) => {
                    losses.push(RvtLossCode::HistoryUnreadable.note(err));
                    Vec::new()
                }
                Err(error) => {
                    give_up_stream(
                        ctx,
                        GLOBAL_HISTORY,
                        error,
                        losses,
                        given_up,
                        RvtLossCode::HistoryUnreadable,
                    )?;
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        let elem_table = if let Some(bytes) = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_ELEM_TABLE,
            losses,
            given_up,
            RvtLossCode::ElemTableUnreadable,
        )? {
            match ctx.run_part(|| parse_elem_table(Some(ctx), &bytes, &schema, &episodes))? {
                Ok(Ok(tbl)) => {
                    let diag = validate_elem_table(&tbl, &bytes);
                    if !diag.strictly_ascending {
                        losses.push(
                            RvtLossCode::ElemTableUnreadable
                                .note("`Global/ElemTable` ids are not strictly ascending"),
                        );
                    }
                    if diag.owner_cycle_count > 0 || diag.self_owned_count > 0 {
                        losses.push(RvtLossCode::ElemTableUnreadable.note(format!(
                            "`Global/ElemTable` owner graph has {} self-owned and {} cyclic entries",
                            diag.self_owned_count, diag.owner_cycle_count
                        )));
                    }
                    tbl
                }
                Ok(Err(err)) => {
                    losses.push(RvtLossCode::ElemTableUnreadable.note(err));
                    ElemTable::default()
                }
                Err(error) => {
                    give_up_stream(
                        ctx,
                        GLOBAL_ELEM_TABLE,
                        error,
                        losses,
                        given_up,
                        RvtLossCode::ElemTableUnreadable,
                    )?;
                    ElemTable::default()
                }
            }
        } else {
            ElemTable::default()
        };

        let partition_table_meta = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_PARTITION_TABLE,
            losses,
            given_up,
            RvtLossCode::PartitionTableUnreadable,
        )?
        .and_then(|bytes| match parse_partition_table(&bytes) {
            Ok(pt) => {
                if pt.replaced_name {
                    losses.push(RvtLossCode::TextReplaced.note(
                        "a partition name holds a UTF-16 code unit that does not decode; U+FFFD stands for it",
                    ));
                }
                Some(pt)
            }
            Err(err) => {
                losses.push(RvtLossCode::PartitionTableUnreadable.note(err));
                None
            }
        });

        let increments = if let Some(bytes) = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_INCREMENT_TABLE,
            losses,
            given_up,
            RvtLossCode::IncrementTableUnreadable,
        )? {
            match ctx.run_part(|| parse_increment_table(Some(ctx), &bytes, &schema))? {
                Ok(Ok(inc)) => inc,
                Ok(Err(err)) => {
                    losses.push(RvtLossCode::IncrementTableUnreadable.note(err));
                    Vec::new()
                }
                Err(error) => {
                    give_up_stream(
                        ctx,
                        GLOBAL_INCREMENT_TABLE,
                        error,
                        losses,
                        given_up,
                        RvtLossCode::IncrementTableUnreadable,
                    )?;
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        let es_catalog = if let Some(bytes) = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_LATEST,
            losses,
            given_up,
            RvtLossCode::EsCatalogUnreadable,
        )? {
            match ctx.run_part(|| decode_catalog(Some(ctx), &bytes, &schema))? {
                Ok(Ok(cat)) => cat,
                Ok(Err(err)) => {
                    losses.push(RvtLossCode::EsCatalogUnreadable.note(err));
                    EsCatalog::default()
                }
                Err(error) => {
                    give_up_stream(
                        ctx,
                        GLOBAL_LATEST,
                        error,
                        losses,
                        given_up,
                        RvtLossCode::EsCatalogUnreadable,
                    )?;
                    EsCatalog::default()
                }
            }
        } else {
            EsCatalog::default()
        };

        let content_documents = read_optional_global(
            ctx,
            snapshot,
            GLOBAL_CONTENT_DOCS,
            losses,
            given_up,
            RvtLossCode::EmbeddedFamilyUnreadable,
        )?
        .unwrap_or_default();
        let content_docs_meta = if content_documents.is_empty() {
            None
        } else {
            match parse_content_documents(&content_documents, &schema) {
                Ok(meta) => Some(meta),
                Err(err) => {
                    losses.push(RvtLossCode::ContentDocumentsUnreadable.note(err));
                    None
                }
            }
        };

        let mut partition_names: Vec<(u32, String)> = snapshot
            .entries()
            .iter()
            .filter_map(|entry| {
                let CompoundEntry::Stream(stream) = entry else {
                    return None;
                };
                let rest = stream.path().strip_prefix(PARTITIONS_PREFIX)?;
                let idx = rest.parse::<u32>().ok()?;
                Some((idx, stream.path().to_owned()))
            })
            .collect();
        partition_names.sort_by_key(|(idx, _)| *idx);

        // Defer reading Partition 0 until `read_all` so it is opened and stripped once.
        let mut release_profile =
            ReleaseProfile::from_document(&schema, basic_info, elem_table.stride, None);
        release_profile.release_year = release_year;

        Ok(Some(Self {
            release_year,
            release_profile,
            schema,
            es_catalog,
            elem_table,
            increments,
            history_meta,
            partition_table_meta,
            content_docs_meta,
            content_documents,
            partition_names,
            copies: CurrentCopyIndex::default(),
            embedded_keys: BTreeSet::new(),
        }))
    }

    fn effective_release(&self) -> Option<u32> {
        if self.release_profile.era == ReleaseEra::TaggedSegments64 {
            self.release_year.max(Some(2024))
        } else if self.release_profile.era != ReleaseEra::Unknown {
            self.release_year.map(|y| y.min(2023))
        } else {
            self.release_year
        }
    }

    /// Walks all partitions to decode channel-102 element records (once per
    /// current copy), embedded family documents, and channel-103 geometry
    /// records (once per current copy).
    pub(crate) fn read_all(
        &mut self,
        ctx: &DecodeContext<'_>,
        snapshot: &CompoundSnapshot<'_>,
        dispatch: &DispatchTable,
        is_family_doc: bool,
        sink: ReadSink<'_>,
    ) -> Result<DocumentOutputs, CodecError> {
        let ReadSink {
            ir,
            losses,
            given_up,
        } = sink;
        let mut model = RvtModel {
            schema_class_count: self.schema.classes.len(),
            elem_table_count: self.elem_table.entries.len(),
            ..RvtModel::default()
        };
        let mut placement = PlacementData::default();
        let mut building = BuildingModel::default();
        let mut views_data = ViewsData::default();
        let mut families = FamilyCollector::default();
        let mut settings_omitted: BTreeMap<String, usize> = BTreeMap::new();

        if let Some(pt) = &self.partition_table_meta {
            for entry in &pt.entries {
                placement.worksets.push(WorksetRecord {
                    id: entry.id,
                    name: entry.name.clone(),
                    kind: entry.kind,
                    visible_default: None,
                });
            }
        }

        let mut effective_release = self.effective_release();
        let present_partitions: BTreeSet<u32> =
            self.partition_names.iter().map(|(i, _)| *i).collect();
        let need_copy_pass = self.partition_names.len() > 1;

        let mut family_keys_found: BTreeMap<[u8; 16], EmbeddedFamilyInfo> = BTreeMap::new();
        let mut live_key_cache: BTreeMap<[u8; 16], bool> = BTreeMap::new();
        let mut main102_groups: Vec<StashedGroup> = Vec::new();
        let mut main103_groups: Vec<StashedGroup> = Vec::new();
        let mut helper_curve_elems: BTreeSet<u64> = BTreeSet::new();
        let mut first_hdr_captured = false;
        let mut budget_err_by_class: BTreeMap<String, (usize, u64, String)> = BTreeMap::new();

        // Single partition walk: open, page-strip, and inflate every needed
        // group once. Live embedded families are decoded immediately and
        // dropped; main ch102/ch103 groups are kept only until decoded below.
        for (part_idx, path) in self.partition_names.clone() {
            let Some(entry) = snapshot.stream(&path) else {
                continue;
            };
            let view = match read_bounded_stream(ctx, snapshot, entry, MAX_PARTITION_STORED_BYTES)?
            {
                Ok(v) => v,
                Err(reason) => {
                    losses.push(RvtLossCode::PartitionUnreadable.note(reason));
                    continue;
                }
            };
            let stored = view.window();
            if !first_hdr_captured {
                first_hdr_captured = true;
                let hdr0 = View::u32_le_at(stored, 0);
                let basic_year = self.release_year;
                let mut refreshed =
                    ReleaseProfile::from_document(&self.schema, None, self.elem_table.stride, hdr0);
                refreshed.release_year = basic_year;
                self.release_profile = refreshed;
                effective_release = self.effective_release();
            }
            let prepared = match ctx.run_part(|| strip_pages_ctx(Some(ctx), stored))? {
                Ok(p) => p,
                Err(error) => {
                    let reason = error.to_string();
                    let part = Part::new("rvt", "partition", view, [ArenaClass::Model])
                        .named(path.clone())
                        .digest_only();
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    losses.push(
                        RvtLossCode::PartitionUnreadable
                            .note(format!("`{path}` page stripping failed: {reason}")),
                    );
                    continue;
                }
            };
            let walk_res = match ctx.run_part(|| {
                walk_partition_prepared(
                    Some(ctx),
                    prepared.as_ref(),
                    &self.schema,
                    |content_key, channel| {
                        if let Some(key) = content_key {
                            self.embedded_keys.insert(key);
                            let live = *live_key_cache.entry(key).or_insert_with(|| {
                                key_in_content_documents(&self.content_documents, &key)
                            });
                            return live
                                && (channel == ELEMENT_CHANNEL || channel == GEOMETRY_CHANNEL);
                        }
                        channel == ELEMENT_CHANNEL || channel == GEOMETRY_CHANNEL
                    },
                    |group, bytes| {
                        let records = match group_records(group, &bytes, effective_release) {
                            Ok(r) => r,
                            Err(err) => {
                                losses.push(RvtLossCode::PartitionUnreadable.note(format!(
                                    "`{path}` group at {} failed: {err}",
                                    group.first_marker_offset
                                )));
                                return Ok(());
                            }
                        };
                        if let Some(key) = group.content_key {
                            // The filter closure above only retains live keys.
                            let live = true;
                            let info = family_keys_found.entry(key).or_insert_with(|| {
                                EmbeddedFamilyInfo {
                                    in_content_documents: live,
                                    ..EmbeddedFamilyInfo::default()
                                }
                            });
                            info.partitions.insert(part_idx);
                            info.channels.insert(group.channel);
                            if group.channel == ELEMENT_CHANNEL {
                                for rec in records {
                                    let Some(body) = bytes.get(rec.body_start..rec.body_end) else {
                                        continue;
                                    };
                                    let cname = View::u16_le_at(body, 0)
                                        .and_then(|t| self.schema.class(t))
                                        .map_or("<unknown>", |c| c.name.as_ref());
                                    info.ch102_record_count =
                                        info.ch102_record_count.checked_add(1).unwrap_or(info.ch102_record_count);
                                    let cls_slot =
                                        info.class_counts.entry(cname.to_owned()).or_insert(0);
                                    *cls_slot = cls_slot.checked_add(1).unwrap_or(*cls_slot);
                                    if live && dispatch.is_family_class(cname) {
                                        let limits = GraphLimits::for_body_len(body.len());
                                        match ctx.run_part(|| {
                                            decode_graph(
                                                Some(ctx),
                                                body,
                                                &self.schema,
                                                Some(&self.es_catalog),
                                                &limits,
                                            )
                                        })? {
                                            Ok(Ok(graph)) => {
                                                families.ingest_class(
                                                    DocKey::Family(key),
                                                    rec.id,
                                                    cname,
                                                    &graph,
                                                );
                                            }
                                            Ok(Err(err)) => {
                                                let code = match err {
                                                    ReadError::BudgetExceeded(_) => {
                                                        RvtLossCode::RecordBudgetExceeded
                                                    }
                                                    _ => RvtLossCode::FormUnreadable,
                                                };
                                                losses.push(code.note(format!(
                                                    "embedded family `{cname}` record {} failed graph decode: {err}",
                                                    rec.id
                                                )));
                                            }
                                            Err(error) => {
                                                let reason = error.to_string();
                                                let part = Part::at(
                                                    "rvt",
                                                    "element-record",
                                                    rec.id,
                                                    body,
                                                    [ArenaClass::Model],
                                                )
                                                .named(cname)
                                                .digest_only();
                                                given_up.push(ctx.give_up_part(
                                                    part,
                                                    Cause::Unreadable,
                                                    error,
                                                )?);
                                                losses.push(RvtLossCode::FormUnreadable.note(
                                                    format!(
                                                        "embedded family `{cname}` record {} failed graph decode: {reason}",
                                                        rec.id
                                                    ),
                                                ));
                                            }
                                        }
                                    }
                                }
                            } else if live && group.channel == GEOMETRY_CHANNEL {
                                for rec in records {
                                    let Some(body) = bytes.get(rec.body_start..rec.body_end) else {
                                        continue;
                                    };
                                    let cname = View::u16_le_at(body, 0)
                                        .and_then(|t| self.schema.class(t))
                                        .map_or("", |c| c.name.as_ref());
                                    if cname == "GElement" {
                                        let limits = GraphLimits::for_body_len(body.len());
                                        match ctx.run_part(|| {
                                            decode_graph(
                                                Some(ctx),
                                                body,
                                                &self.schema,
                                                Some(&self.es_catalog),
                                                &limits,
                                            )
                                        })? {
                                            Ok(Ok(graph)) => {
                                                families.ingest_ch103_bbox(
                                                    DocKey::Family(key),
                                                    rec.id,
                                                    &graph,
                                                );
                                            }
                                            Ok(Err(err)) => {
                                                let code = match err {
                                                    ReadError::BudgetExceeded(_) => {
                                                        RvtLossCode::RecordBudgetExceeded
                                                    }
                                                    _ => RvtLossCode::SolidMalformed,
                                                };
                                                losses.push(code.note(format!(
                                                    "embedded family GElement {} decode failed: {err}",
                                                    rec.id
                                                )));
                                            }
                                            Err(error) => {
                                                let reason = error.to_string();
                                                let part = Part::at(
                                                    "rvt",
                                                    "geometry-record",
                                                    rec.id,
                                                    body,
                                                    [ArenaClass::Model],
                                                )
                                                .named("GElement")
                                                .digest_only();
                                                given_up.push(ctx.give_up_part(
                                                    part,
                                                    Cause::Unreadable,
                                                    error,
                                                )?);
                                                losses.push(RvtLossCode::SolidMalformed.note(
                                                    format!(
                                                        "embedded family GElement {} decode failed: {reason}",
                                                        rec.id
                                                    ),
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                            return Ok(());
                        }

                        if need_copy_pass {
                            for &rec in &records {
                                self.copies.note_holder(group.channel, rec.id, part_idx);
                            }
                        }
                        let stashed = StashedGroup {
                            part_idx,
                            data: bytes,
                            records,
                        };
                        if group.channel == ELEMENT_CHANNEL {
                            main102_groups.push(stashed);
                        } else if group.channel == GEOMETRY_CHANNEL {
                            main103_groups.push(stashed);
                        }
                        Ok(())
                    },
                )
            })? {
                Ok(res) => res,
                Err(error) => {
                    let reason = error.to_string();
                    let part = Part::new("rvt", "partition", view, [ArenaClass::Model])
                        .named(path.clone())
                        .digest_only();
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    losses.push(
                        RvtLossCode::PartitionUnreadable
                            .note(format!("`{path}` walk failed: {reason}")),
                    );
                    continue;
                }
            };
            match walk_res {
                Ok(stats) => {
                    if stats.crc_mismatch > 0 {
                        losses.push(RvtLossCode::MemberChecksumMismatch.note(format!(
                            "`{path}` had {} gzip member(s) with checksum mismatch",
                            stats.crc_mismatch
                        )));
                    }
                }
                Err(err) => {
                    let mut report = crate::recovery::RecoveryReport::default();
                    let resync_res = ctx.run_part(|| {
                        crate::recovery::resync_gzip_members_prepared(
                            Some(ctx),
                            &path,
                            prepared.as_ref(),
                            stored.len(),
                            8,
                            &mut report,
                            |_off, _data, _crc_ok| Ok(()),
                        )
                    })?;
                    match resync_res {
                        Ok(resync) => {
                            losses.push(RvtLossCode::PartitionUnreadable.note(format!(
                                "`{path}` walk stopped ({err}); resync saw {} surviving member(s), {} failed",
                                resync.recovered_members, resync.failed_members
                            )));
                            report.into_loss_notes(losses);
                        }
                        Err(error) => {
                            let reason = error.to_string();
                            let part = Part::new("rvt", "partition", view, [ArenaClass::Model])
                                .named(path.clone())
                                .digest_only();
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                            losses.push(RvtLossCode::PartitionUnreadable.note(format!(
                                "`{path}` walk stopped ({err}); resync stopped ({reason})"
                            )));
                        }
                    }
                }
            }
        }

        if need_copy_pass {
            self.copies
                .finalize(&self.elem_table, &self.increments, &present_partitions);
        }

        // Decode winning main-document channel-102 records and cross-link
        // `Family` elements directly via `FamilyDocument.m_contentDocGUID`.
        for group in main102_groups {
            for rec in group.records {
                if need_copy_pass {
                    let (is_current, outside_route) =
                        self.copies.check(ELEMENT_CHANNEL, rec.id, group.part_idx);
                    if !is_current {
                        model.stats.skipped_historical = model
                            .stats
                            .skipped_historical
                            .checked_add(1)
                            .unwrap_or(model.stats.skipped_historical);
                        continue;
                    }
                    if outside_route {
                        model.stats.current_outside_route = model
                            .stats
                            .current_outside_route
                            .checked_add(1)
                            .unwrap_or(model.stats.current_outside_route);
                    }
                }
                let Some(body) = group.data.get(rec.body_start..rec.body_end) else {
                    continue;
                };
                if body.is_empty() {
                    continue;
                }
                model.stats.total_records = model
                    .stats
                    .total_records
                    .checked_add(1)
                    .unwrap_or(model.stats.total_records);
                let tag = View::u16_le_at(body, 0).unwrap_or(0);
                let class_name = self
                    .schema
                    .class(tag)
                    .map_or_else(|| format!("<tag:{tag}>"), |c| c.name.to_string());

                let limits = GraphLimits::for_body_len(body.len());
                match ctx.run_part(|| {
                    decode_graph(
                        Some(ctx),
                        body,
                        &self.schema,
                        Some(&self.es_catalog),
                        &limits,
                    )
                })? {
                    Ok(Ok(graph)) => {
                        if graph.is_complete() {
                            model.stats.complete_records = model
                                .stats
                                .complete_records
                                .checked_add(1)
                                .unwrap_or(model.stats.complete_records);
                        } else {
                            model.stats.short_records = model
                                .stats
                                .short_records
                                .checked_add(1)
                                .unwrap_or(model.stats.short_records);
                            let slot = model
                                .stats
                                .short_by_class
                                .entry(class_name.clone())
                                .or_insert(0);
                            *slot = slot.checked_add(1).unwrap_or(*slot);
                        }
                        let mut summary =
                            self.extract_summary(rec.id, DocKey::Main, &class_name, &graph);
                        params::capture_element_data(
                            &mut summary,
                            &graph,
                            &self.es_catalog,
                            &mut model,
                        );
                        crate::looks::materials::capture_type_materials(
                            &summary, &graph, &mut model,
                        );
                        let handled_dispatch = {
                            let mut sink = ElementSink {
                                doc_key: DocKey::Main,
                                model: &mut model,
                                placement: &mut placement,
                                building: &mut building,
                                views: &mut views_data,
                                families: &mut families,
                            };
                            dispatch.dispatch(&summary, &graph, &mut sink)
                        };
                        if class_name == "Family" && !family_keys_found.is_empty() {
                            if let Some((_, fd)) = graph.objects_of_class("FamilyDocument").next() {
                                if let Some(key) = fd
                                    .field("m_contentDocGUID")
                                    .and_then(crate::value::FieldValue::as_guid_deep)
                                {
                                    if let Some(info) = family_keys_found.get_mut(&key) {
                                        info.family_element_ids.push(rec.id);
                                        if let Some(fam) = model.families.get_mut(&rec.id) {
                                            fam.content_key = Some(key);
                                            fam.in_content_documents = info.in_content_documents;
                                        }
                                    }
                                }
                            }
                        }
                        if !handled_dispatch {
                            if views::is_settings_only_class(&class_name) {
                                let slot = settings_omitted.entry(class_name.clone()).or_insert(0);
                                *slot = slot.checked_add(1).unwrap_or(*slot);
                            } else {
                                let slot = model
                                    .stats
                                    .unread_classes
                                    .entry(class_name.clone())
                                    .or_insert(0);
                                *slot = slot.checked_add(1).unwrap_or(*slot);
                            }
                        }
                        if class_name == "CurveElem"
                            && geometry::traversal::is_helper_curve_elem(&graph)
                        {
                            helper_curve_elems.insert(rec.id);
                        }
                        model.elements.insert(rec.id, summary);
                    }
                    Ok(Err(err)) => {
                        model.stats.error_records = model
                            .stats
                            .error_records
                            .checked_add(1)
                            .unwrap_or(model.stats.error_records);
                        if matches!(err, ReadError::BudgetExceeded(_)) {
                            let entry = budget_err_by_class
                                .entry(class_name.clone())
                                .or_insert_with(|| (0, rec.id, err.to_string()));
                            entry.0 = entry.0.checked_add(1).unwrap_or(entry.0);
                        } else {
                            let count = model
                                .stats
                                .error_by_class
                                .entry(class_name.clone())
                                .or_insert(0);
                            if *count == 0 {
                                losses.push(
                                    RvtLossCode::RecordMalformed
                                        .note(format!("element {} ({class_name}): {err}", rec.id)),
                                );
                            }
                            *count = count.checked_add(1).unwrap_or(*count);
                        }
                    }
                    Err(error) => {
                        model.stats.error_records = model
                            .stats
                            .error_records
                            .checked_add(1)
                            .unwrap_or(model.stats.error_records);
                        let part =
                            Part::at("rvt", "element-record", rec.id, body, [ArenaClass::Model])
                                .named(class_name.clone())
                                .digest_only();
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    }
                }
            }
        }
        for (cls, (cnt, first_id, first_err)) in budget_err_by_class {
            let suffix = if cnt > 1 {
                format!(" ({cnt} records total)")
            } else {
                String::new()
            };
            losses.push(
                RvtLossCode::RecordBudgetExceeded
                    .note(format!("element {first_id} ({cls}): {first_err}{suffix}")),
            );
        }
        model.embedded_families = family_keys_found;
        params::resolve_family_slots(&mut model);
        model.link_family_symbols();
        model.resolve_references();

        // Decode winning main-document channel-103 records from the already
        // inflated buffers now that every element's owner class is known.
        let gstyle_categories: BTreeMap<u64, i64> = model
            .gstyles
            .iter()
            .filter_map(|(&id, gs)| gs.category_id.map(|cid| (id, cid)))
            .collect();
        let mut geom_ctx = ReadGeometryCtx {
            ctx,
            is_family_doc,
            model: &model,
            helper_curve_elems: &helper_curve_elems,
            gstyle_categories: &gstyle_categories,
            families: &mut families,
            ir,
            losses,
            given_up,
        };
        let mut elem_geoms: BTreeMap<u64, ElementGeometry> = BTreeMap::new();
        let mut geom_stats = GeometryStats::default();
        let root_id = ids::root_definition_id();
        for group in main103_groups {
            for rec in group.records {
                if need_copy_pass {
                    let (is_current, _) =
                        self.copies.check(GEOMETRY_CHANNEL, rec.id, group.part_idx);
                    if !is_current {
                        continue;
                    }
                }
                let Some(body) = group.data.get(rec.body_start..rec.body_end) else {
                    continue;
                };
                if body.is_empty() {
                    geom_stats.records_empty = geom_stats
                        .records_empty
                        .checked_add(1)
                        .unwrap_or(geom_stats.records_empty);
                    continue;
                }
                self.decode_ch103_record(
                    &mut geom_ctx,
                    &root_id,
                    rec.id,
                    body,
                    &mut elem_geoms,
                    &mut geom_stats,
                )?;
            }
        }

        Ok(DocumentOutputs {
            model,
            placement,
            building,
            views: views_data,
            families,
            settings_omitted,
            elem_geoms,
            geom_stats,
        })
    }

    fn decode_ch103_record(
        &self,
        rc: &mut ReadGeometryCtx<'_, '_>,
        root_id: &cadmpeg_ir::ids::ProductDefinitionId,
        rec_id: u64,
        body: &[u8],
        elem_geoms: &mut BTreeMap<u64, ElementGeometry>,
        stats: &mut GeometryStats,
    ) -> Result<(), CodecError> {
        let owner_class = rc
            .model
            .elements
            .get(&rec_id)
            .map_or("", |e| e.class_name.as_str());
        // Spatial zones/rooms carry bounding volumes, not building solids;
        // linked models remain external named references without embedded bodies;
        // sketch, datum, analytical, curtain-grid, camera, and helper curves
        // are not element shape geometry.
        if matches!(
            owner_class,
            "RoomElem"
                | "Space"
                | "Area"
                | "ZoneElement"
                | "GenericZone"
                | "RvtLinkSymbol"
                | "RvtLinkInstance"
        ) || geometry::traversal::is_excluded_helper_class(owner_class)
            || (owner_class == "CurveElem" && rc.helper_curve_elems.contains(&rec_id))
        {
            return Ok(());
        }
        let is_sym = matches!(
            owner_class,
            "FamilySymbol" | "SysPanelFamSym" | "SysMullionFamSym"
        );
        let owner_def = if rc.is_family_doc && !is_sym {
            root_id.clone()
        } else if is_sym {
            ids::family_type_definition_id(DocKey::Main, rec_id)
        } else {
            ids::inplace_definition_id(DocKey::Main, rec_id)
        };
        let limits = GraphLimits::for_body_len(body.len());
        match rc.ctx.run_part(|| {
            decode_graph(
                Some(rc.ctx),
                body,
                &self.schema,
                Some(&self.es_catalog),
                &limits,
            )
        })? {
            Ok(Ok(graph)) => {
                stats.records_decoded = stats
                    .records_decoded
                    .checked_add(1)
                    .unwrap_or(stats.records_decoded);
                rc.families.ingest_ch103_bbox(DocKey::Main, rec_id, &graph);
                let eg = geometry::decode_element_geometry(
                    &geometry::ElementGeomCtx {
                        doc: DocKey::Main,
                        elem_id: rec_id,
                        owner_class,
                        owner_def: &owner_def,
                        gstyle_categories: Some(rc.gstyle_categories),
                    },
                    &graph,
                    rc.ir,
                    stats,
                    rc.losses,
                );
                if eg.has_own_model_bodies
                    || !eg.bodies.is_empty()
                    || !eg.tessellations.is_empty()
                    || !eg.face_materials.is_empty()
                    || !eg.mesh_materials.is_empty()
                    || eg.instance_count > 0
                {
                    elem_geoms.insert(rec_id, eg);
                }
            }
            Ok(Err(err)) => {
                stats.records_malformed = stats
                    .records_malformed
                    .checked_add(1)
                    .unwrap_or(stats.records_malformed);
                let code = match err {
                    ReadError::BudgetExceeded(_) => RvtLossCode::RecordBudgetExceeded,
                    _ => RvtLossCode::SolidMalformed,
                };
                rc.losses.push(code.note(format!(
                    "element {rec_id} ({owner_class}): channel-103 decode failed: {err}"
                )));
            }
            Err(error) => {
                stats.records_malformed = stats
                    .records_malformed
                    .checked_add(1)
                    .unwrap_or(stats.records_malformed);
                let reason = error.to_string();
                let part = Part::at("rvt", "geometry-record", rec_id, body, [ArenaClass::Model])
                    .named(owner_class)
                    .digest_only();
                rc.given_up
                    .push(rc.ctx.give_up_part(part, Cause::Unreadable, error)?);
                rc.losses.push(RvtLossCode::SolidMalformed.note(format!(
                    "element {rec_id} ({owner_class}): channel-103 decode failed: {reason}"
                )));
            }
        }
        Ok(())
    }

    fn extract_summary(
        &self,
        id: u64,
        doc: DocKey,
        class_name: &str,
        graph: &ObjectGraph,
    ) -> ElementSummary {
        let elem_table = &self.elem_table;
        let root = graph.root();
        let get_id = |field: &str| -> Option<u64> {
            let raw = root?.field(field)?.as_elem_id()?;
            (raw > 0).then(|| u64::try_from(raw).ok()).flatten()
        };
        let category_id = root
            .and_then(|r| r.field("m_categoryId"))
            .and_then(crate::value::FieldValue::as_elem_id)
            .filter(|&v| v != -1);
        let type_id = get_id("m_typeId");
        let level_id = get_id("m_assocLevelId").or_else(|| get_id("m_levelId"));
        let owner_id = elem_table
            .entries
            .get(&id)
            .and_then(|e| e.owning_element_id)
            .or_else(|| get_id("m_unplacedOwnerId"));
        let name = root
            .and_then(|r| r.field("m_name").or_else(|| r.field("m_strName")))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let created_phase_id = get_id("m_createdPhaseId");
        let demolished_phase_id = get_id("m_demolishedPhaseId");
        let design_option_id = get_id("m_designOptionId");
        let group_id = get_id("m_groupId");
        let workset_id = elem_table
            .entries
            .get(&id)
            .map(|e| e.partition_id)
            .filter(|&v| v >= 0);

        ElementSummary {
            id,
            doc: Some(doc),
            class_name: class_name.to_owned(),
            category_id,
            type_id,
            level_id,
            owner_id,
            name,
            created_phase_id,
            demolished_phase_id,
            design_option_id,
            group_id,
            workset_id,
        }
    }
}

struct ReadGeometryCtx<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    is_family_doc: bool,
    model: &'a RvtModel,
    helper_curve_elems: &'a BTreeSet<u64>,
    gstyle_categories: &'a BTreeMap<u64, i64>,
    families: &'a mut FamilyCollector,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    given_up: &'a mut Vec<GivenUpPart>,
}

fn give_up_stream(
    ctx: &DecodeContext<'_>,
    path: &str,
    error: CodecError,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
    code: RvtLossCode,
) -> Result<(), CodecError> {
    let reason = error.to_string();
    let part = Part::at("rvt", "stream", 0, &[], [ArenaClass::Model])
        .named(path)
        .digest_only();
    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
    losses.push(code.note(format!("`{path}` failed: {reason}")));
    Ok(())
}

fn read_optional_global(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    path: &str,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
    code: RvtLossCode,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(entry) = snapshot.stream(path) else {
        return Ok(None);
    };
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_SINGLE_STREAM_STORED_BYTES)? {
        Ok(v) => v,
        Err(reason) => {
            losses.push(code.note(reason));
            return Ok(None);
        }
    };
    match ctx.run_part(|| inflate_stream_view(ctx, path, view, 8))? {
        Ok(Ok((_, member, _))) => {
            if !member.trailer_ok() {
                losses.push(RvtLossCode::MemberChecksumMismatch.note(format!(
                    "`{path}` gzip trailer mismatch (crc_ok={}, isize_ok={})",
                    member.crc_ok, member.isize_ok
                )));
            }
            Ok(Some(member.data))
        }
        Ok(Err(err)) => {
            losses.push(code.note(format!("`{path}` inflate failed: {err:?}")));
            Ok(None)
        }
        Err(error) => {
            let reason = error.to_string();
            let part = Part::new("rvt", "stream", view, [ArenaClass::Model])
                .named(path)
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            losses.push(code.note(format!("`{path}` inflate failed: {reason}")));
            Ok(None)
        }
    }
}
