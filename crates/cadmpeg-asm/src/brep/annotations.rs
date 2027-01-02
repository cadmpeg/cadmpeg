// SPDX-License-Identifier: Apache-2.0
//! Source locations for decoded and synthetic ASM entities.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::attributes::unknown_record_id;
use super::dense::{
    u32_to_usize, IdCache, ReachableBits, RecordKind, RecordTableView, R_COMPUTED_EDGE_RANGE,
    R_CURVE, R_CURVE_FORWARD_USE, R_CURVE_REVERSED_USE, R_EMITTED_ATTR, R_EMITTED_ENTITY,
    R_EMITTED_PROC_CURVE, R_EMITTED_PROC_CURVE_REVERSED, R_EMITTED_PROC_SURF, R_EMITTED_UNKNOWN,
    R_PCURVE,
};
use super::{AsmBrep, Carriers};
use crate::ids::{brep_id, brep_key, IdFormat};
use crate::sab::Record;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AttributeId, CurveId, Identity, PcurveId, ProceduralCurveId, ProceduralSurfaceId,
};
use cadmpeg_ir::{Exactness, StreamName};

use crate::fast_hash::{FastMap, FastSet};
use cadmpeg_core::parallelism::Schedule;

/// Provenance tag for a source record or a synthetic procedural entity.
#[derive(Debug, Clone)]
pub enum AnnotationTag {
    /// The full name stored by a source SAB record.
    Record(String),
    /// A procedural surface definition.
    ProceduralSurface,
    /// A procedural curve definition.
    ProceduralCurve,
    /// An embedded procedural surface support.
    ProceduralSupport,
    /// An embedded procedural curve child.
    ProceduralCurveChild,
}

impl AnnotationTag {
    /// Stable text used by the annotation wire.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Record(name) => name,
            Self::ProceduralSurface => "procedural_surface",
            Self::ProceduralCurve => "procedural_curve",
            Self::ProceduralSupport => "procedural_support",
            Self::ProceduralCurveChild => "procedural_curve_child",
        }
    }
}

/// One sparse v1 annotation produced while SAB record offsets are available.
#[derive(Debug)]
pub struct AnnotationRecord {
    /// Globally unique IR entity id.
    pub id: Identity,
    /// Where the source stores the record. `None` is a record that the decoder
    /// builds itself, which `docs/cadir-v11.md` §3.2 marks derived as a whole.
    pub source: Option<AnnotationSource>,
}

impl AnnotationRecord {
    /// The row of a record that the decoder builds itself.
    #[must_use]
    pub fn built(id: impl Into<Identity>) -> Self {
        Self {
            id: id.into(),
            source: None,
        }
    }

    /// Marks in `annotations` what the decoder computed of this record.
    ///
    /// # Errors
    ///
    /// The refusal of a derived field.
    pub fn mark(&self, annotations: &mut AnnotationBuilder) -> Result<(), CodecError> {
        match &self.source {
            Some(source) => {
                for field in &source.derived_fields {
                    annotations.derived(&self.id, field)?;
                }
            }
            None => {
                annotations.exactness(&self.id, Exactness::Derived);
            }
        }
        Ok(())
    }
}

/// The source record that states an entity.
#[derive(Debug)]
pub struct AnnotationSource {
    /// BREP ZIP entry containing the source SAB record.
    pub stream: String,
    /// Byte offset in the decompressed ASM stream.
    pub offset: u64,
    /// Source SAB record name or synthetic annotation kind.
    pub tag: AnnotationTag,
    /// Serialized fields whose values were canonically derived.
    pub derived_fields: Vec<&'static str>,
}

const ANNOTATE_SORT_THRESHOLD: usize = 4_096;
const ANNOTATE_PARALLEL_SORT_THRESHOLD: usize = 16_384;

#[inline]
fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn slice_lcp(entries: &[(&AnnotationRecord, usize)]) -> usize {
    let Some((first, _)) = entries.first() else {
        return 0;
    };
    let mut prefix = first.id.as_str().as_bytes();
    for (record, _) in &entries[1..] {
        let len = common_prefix_len(prefix, record.id.as_str().as_bytes());
        prefix = &prefix[..len];
        if prefix.is_empty() {
            break;
        }
    }
    prefix.len()
}

fn merge_lcp_runs<'a>(
    left: &[(&'a AnnotationRecord, usize)],
    right: &[(&'a AnnotationRecord, usize)],
) -> Vec<(&'a AnnotationRecord, usize)> {
    let (Some(&(l_first, _)), Some(&(l_last, _))) = (left.first(), left.last()) else {
        return right.to_vec();
    };
    let (Some(&(r_first, _)), Some(&(r_last, _))) = (right.first(), right.last()) else {
        return left.to_vec();
    };
    let lcp = common_prefix_len(
        l_first.id.as_str().as_bytes(),
        l_last.id.as_str().as_bytes(),
    );
    let lcp = common_prefix_len(
        &l_first.id.as_str().as_bytes()[..lcp],
        r_first.id.as_str().as_bytes(),
    );
    let lcp = common_prefix_len(
        &l_first.id.as_str().as_bytes()[..lcp],
        r_last.id.as_str().as_bytes(),
    );
    let mut out = if let Some(cap) = left.len().checked_add(right.len()) {
        Vec::with_capacity(cap)
    } else {
        Vec::new()
    };
    let (mut li, mut ri) = (0_usize, 0_usize);
    while li < left.len() && ri < right.len() {
        let l = left[li];
        let r = right[ri];
        let cmp = l.0.id.as_str().as_bytes()[lcp..]
            .cmp(&r.0.id.as_str().as_bytes()[lcp..])
            .then_with(|| l.1.cmp(&r.1));
        if cmp.is_le() {
            out.push(l);
            let Some(next) = li.checked_add(1) else {
                break;
            };
            li = next;
        } else {
            out.push(r);
            let Some(next) = ri.checked_add(1) else {
                break;
            };
            ri = next;
        }
    }
    out.extend_from_slice(&left[li..]);
    out.extend_from_slice(&right[ri..]);
    out
}

fn sort_records_lcp<'a>(entries: &mut Vec<(&'a AnnotationRecord, usize)>, workers: usize) {
    if workers <= 1 || entries.len() < ANNOTATE_PARALLEL_SORT_THRESHOLD {
        let lcp = slice_lcp(entries);
        entries.sort_unstable_by(|a, b| {
            a.0.id.as_str().as_bytes()[lcp..]
                .cmp(&b.0.id.as_str().as_bytes()[lcp..])
                .then_with(|| a.1.cmp(&b.1))
        });
        return;
    }
    let chunk_count = workers.min(entries.len() / 2_048).max(1);
    let Some(chunk_len) = entries
        .len()
        .checked_sub(1)
        .and_then(|last| last.checked_div(chunk_count))
        .and_then(|q| q.checked_add(1))
    else {
        return;
    };
    let schedule = Schedule::at_once(workers);
    let chunks: Vec<&mut [(&'a AnnotationRecord, usize)]> = entries.chunks_mut(chunk_len).collect();
    let mut runs = schedule.map_owned(chunks, |chunk: &mut [(&'a AnnotationRecord, usize)]| {
        let lcp = slice_lcp(chunk);
        chunk.sort_unstable_by(|a, b| {
            a.0.id.as_str().as_bytes()[lcp..]
                .cmp(&b.0.id.as_str().as_bytes()[lcp..])
                .then_with(|| a.1.cmp(&b.1))
        });
        chunk.to_vec()
    });
    while runs.len() > 1 {
        let odd = if runs.len() % 2 == 1 {
            runs.pop()
        } else {
            None
        };
        let mut pairs = Vec::with_capacity(runs.len() / 2);
        let mut rest = runs.into_iter();
        while let (Some(left), Some(right)) = (rest.next(), rest.next()) {
            pairs.push((left, right));
        }
        runs = schedule.map_owned(pairs, |(left, right)| merge_lcp_runs(&left, &right));
        runs.extend(odd);
    }
    *entries = runs.pop().unwrap_or_default();
}

/// Adds `records` to `annotations`, each under the document stream name that
/// `stream_name` gives to its kernel stream.
///
/// # Errors
///
/// The refusal of a derived field.
pub fn annotate<'a>(
    annotations: &mut AnnotationBuilder,
    records: impl IntoIterator<Item = &'a AnnotationRecord>,
    stream_name: impl Fn(&str) -> StreamName,
) -> Result<(), CodecError> {
    let iter = records.into_iter();
    let (lower, upper) = iter.size_hint();
    if upper.is_some_and(|max| max < ANNOTATE_SORT_THRESHOLD) {
        return annotate_direct(annotations, iter, stream_name);
    }
    let mut entries: Vec<(&'a AnnotationRecord, usize)> = Vec::with_capacity(lower);
    for (pos, record) in iter.enumerate() {
        entries.push((record, pos));
    }
    if entries.len() < ANNOTATE_SORT_THRESHOLD {
        return annotate_direct(
            annotations,
            entries.into_iter().map(|(record, _)| record),
            stream_name,
        );
    }
    annotate_sorted_with_workers(
        annotations,
        entries,
        stream_name,
        cadmpeg_core::parallelism(),
    )
}

fn annotate_direct<'a>(
    annotations: &mut AnnotationBuilder,
    records: impl IntoIterator<Item = &'a AnnotationRecord>,
    stream_name: impl Fn(&str) -> StreamName,
) -> Result<(), CodecError> {
    let mut last: Option<(&str, StreamHandle)> = None;
    for record in records {
        if let Some(source) = &record.source {
            let stream = match &last {
                Some((name, handle)) if *name == source.stream => handle,
                _ => {
                    let handle = StreamHandle::new(stream_name(&source.stream));
                    &last.insert((&source.stream, handle)).1
                }
            };
            annotations.note(&record.id, stream, source.offset, Some(source.tag.as_str()));
        }
        record.mark(annotations)?;
    }
    Ok(())
}

fn annotate_sorted_with_workers<'a>(
    annotations: &mut AnnotationBuilder,
    mut entries: Vec<(&'a AnnotationRecord, usize)>,
    stream_name: impl Fn(&str) -> StreamName,
    workers: usize,
) -> Result<(), CodecError> {
    sort_records_lcp(&mut entries, workers);
    let mut streams: FastMap<&'a str, StreamHandle> = FastMap::default();
    let mut idx = 0_usize;
    while idx < entries.len() {
        let id = entries[idx].0.id.as_str();
        let mut end = idx
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("annotation index overflow"))?;
        while end < entries.len() && entries[end].0.id.as_str() == id {
            end = end
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("annotation index overflow"))?;
        }
        let occurrences = &entries[idx..end];
        // Last stored occurrence wins for provenance note; marks union across all occurrences.
        let stored = occurrences
            .iter()
            .rev()
            .find_map(|(record, _)| Some((&record.id, record.source.as_ref()?)));
        if let Some((id, source)) = stored {
            let stream = streams
                .entry(source.stream.as_str())
                .or_insert_with(|| StreamHandle::new(stream_name(&source.stream)));
            annotations.note(id, stream, source.offset, Some(source.tag.as_str()));
        }
        for (record, _) in occurrences {
            record.mark(annotations)?;
        }
        idx = end;
    }
    Ok(())
}

pub(super) struct AnnotationDenseInputs<'a> {
    pub(super) view: &'a RecordTableView,
    pub(super) reach: &'a ReachableBits,
    pub(super) carriers: &'a Carriers,
    pub(super) carrier_out_idx: &'a [u32],
    pub(super) extended_pcurves: &'a FastSet<PcurveId>,
    pub(super) stream: &'a str,
    pub(super) format: IdFormat,
}

fn derived_carrier_fields(
    kind: RecordKind,
    out: &AsmBrep,
    carrier_idx: u32,
) -> &'static [&'static str] {
    let carrier_idx = u32_to_usize(carrier_idx);
    match kind {
        RecordKind::Plane | RecordKind::Cone | RecordKind::Sphere | RecordKind::Torus => {
            let Some(SurfaceGeometry::Solved(surface)) = out
                .surfaces
                .get(carrier_idx)
                .map(|surface| &surface.geometry)
            else {
                return &[];
            };
            match (kind, surface) {
                (RecordKind::Plane, SolvedSurfaceGeometry::Plane(_)) => {
                    &["geometry.value.normal", "geometry.value.u_axis"]
                }
                (
                    RecordKind::Cone,
                    SolvedSurfaceGeometry::Cone(_) | SolvedSurfaceGeometry::Cylinder(_),
                )
                | (RecordKind::Sphere, SolvedSurfaceGeometry::Sphere(_))
                | (RecordKind::Torus, SolvedSurfaceGeometry::Torus(_)) => {
                    &["geometry.value.axis", "geometry.value.ref_direction"]
                }
                _ => &[],
            }
        }
        RecordKind::Straight | RecordKind::Ellipse => {
            let Some(CurveGeometry::Solved(curve)) =
                out.curves.get(carrier_idx).map(|curve| &curve.geometry)
            else {
                return &[];
            };
            match (kind, curve) {
                (RecordKind::Straight, SolvedCurveGeometry::Line(_)) => {
                    &["geometry.value.direction"]
                }
                (RecordKind::Ellipse, SolvedCurveGeometry::Circle(_)) => {
                    &["geometry.value.axis", "geometry.value.ref_direction"]
                }
                (RecordKind::Ellipse, SolvedCurveGeometry::Ellipse(_)) => {
                    &["geometry.value.axis", "geometry.value.major_direction"]
                }
                _ => &[],
            }
        }
        _ => &[],
    }
}

struct Rows<'a, 'ctx> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    stream: &'a str,
}

impl Rows<'_, '_> {
    fn row(
        &self,
        record: &Record,
        id: Identity,
        tag: AnnotationTag,
        derived_fields: Vec<&'static str>,
    ) -> Result<AnnotationRecord, cadmpeg_core::CodecError> {
        self.ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(self.stream.len()),
            "ASM annotation stream",
        )?;
        Ok(AnnotationRecord {
            id,
            source: Some(AnnotationSource {
                stream: self.stream.to_owned(),
                offset: cadmpeg_core::decode::u64_from_index(record.offset),
                tag,
                derived_fields,
            }),
        })
    }

    fn source_row(
        &self,
        record: &Record,
        id: Identity,
        derived_fields: Vec<&'static str>,
    ) -> Result<AnnotationRecord, cadmpeg_core::CodecError> {
        self.row(
            record,
            id,
            AnnotationTag::Record(record.name.clone()),
            derived_fields,
        )
    }

    fn row_pair(
        &self,
        record: &Record,
        id: Identity,
        reversed: Option<Identity>,
        tag: AnnotationTag,
        derived_fields: Vec<&'static str>,
    ) -> Result<(AnnotationRecord, Option<AnnotationRecord>), cadmpeg_core::CodecError> {
        let reversed = match reversed {
            Some(reversed_id) => {
                Some(self.row(record, reversed_id, tag.clone(), derived_fields.clone())?)
            }
            None => None,
        };
        let primary = self.row(record, id, tag, derived_fields)?;
        Ok((primary, reversed))
    }
}

pub(super) fn emit_annotation_records_dense<const DERIVED_ONLY: bool>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    inputs: &AnnotationDenseInputs<'_>,
    id_cache: &mut IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let AnnotationDenseInputs {
        view,
        reach,
        carriers,
        carrier_out_idx,
        extended_pcurves,
        stream,
        format,
    } = *inputs;
    let rows = Rows { ctx, stream };
    let mut checked_heads = FastSet::default();
    for (pos, raw) in records.iter().enumerate() {
        let record = raw.as_ref();
        let kind = view.kinds[pos];
        if kind == RecordKind::Other && !checked_heads.contains(record.head()) {
            unknown_record_id(record, format)?;
            checked_heads.insert(record.head());
        }

        let canon = view.canon_pos(pos);
        let bits = reach.bits(canon);
        if DERIVED_ONLY || (bits & R_EMITTED_ENTITY) != 0 {
            let mut derived_fields =
                derived_carrier_fields(kind, out, carrier_out_idx[canon]).to_vec();
            if (bits & R_COMPUTED_EDGE_RANGE) != 0 {
                derived_fields.push("carrier.param_range");
            }
            let index = view.indices[pos];
            if (bits & R_EMITTED_ENTITY) != 0 {
                if carriers.computed_shapes.contains(&index) {
                    derived_fields.push("geometry");
                }
                if (bits & R_PCURVE) != 0
                    && !extended_pcurves.is_empty()
                    && extended_pcurves.contains(&PcurveId::from(id_cache.for_pos(canon, index)))
                {
                    derived_fields.push("geometry");
                }
            }
            if !DERIVED_ONLY || !derived_fields.is_empty() {
                let id = id_cache.for_pos(canon, index);
                let both = R_CURVE | R_CURVE_FORWARD_USE | R_CURVE_REVERSED_USE;
                let reversed =
                    ((bits & R_EMITTED_ENTITY) != 0 && (bits & both) == both).then(|| {
                        brep_id!(format, CurveId, "entity", brep_key!(index, ":reversed")).into()
                    });
                let (primary, reversed) = rows.row_pair(
                    record,
                    id,
                    reversed,
                    AnnotationTag::Record(record.name.clone()),
                    derived_fields,
                )?;
                out.annotation_records.push(primary);
                out.annotation_records.extend(reversed);
            }
        }
        if DERIVED_ONLY {
            continue;
        }
        if (bits & R_EMITTED_ATTR) != 0 {
            let id = brep_id!(format, AttributeId, "attribute", record.index).into();
            out.annotation_records
                .push(rows.source_row(record, id, Vec::new())?);
        }
        if (bits & R_EMITTED_UNKNOWN) != 0 {
            let id = unknown_record_id(record, format)?.into();
            out.annotation_records
                .push(rows.source_row(record, id, Vec::new())?);
        }
        if (bits & R_EMITTED_PROC_SURF) != 0 {
            let id = brep_id!(
                format,
                ProceduralSurfaceId,
                "procedural_surface",
                record.index
            )
            .into();
            out.annotation_records.push(rows.row(
                record,
                id,
                AnnotationTag::ProceduralSurface,
                Vec::new(),
            )?);
        }
        if (bits & R_EMITTED_PROC_CURVE) != 0 {
            let id = brep_id!(format, ProceduralCurveId, "procedural_curve", record.index).into();
            let reversed = ((bits & R_EMITTED_PROC_CURVE_REVERSED) != 0).then(|| {
                brep_id!(
                    format,
                    ProceduralCurveId,
                    "procedural_curve",
                    brep_key!(record.index, ":reversed")
                )
                .into()
            });
            let (primary, reversed) = rows.row_pair(
                record,
                id,
                reversed,
                AnnotationTag::ProceduralCurve,
                Vec::new(),
            )?;
            out.annotation_records.push(primary);
            out.annotation_records.extend(reversed);
        }
    }
    if DERIVED_ONLY {
        return Ok(());
    }
    for (index, entity_id, tag) in carriers
        .procedural_support_sources
        .iter()
        .map(|(index, id)| (index, id.as_ref(), AnnotationTag::ProceduralSupport))
        .chain(
            carriers
                .procedural_curve_child_sources
                .iter()
                .map(|(index, id)| (index, id.as_ref(), AnnotationTag::ProceduralCurveChild)),
        )
    {
        let record = view
            .pos_of(*index)
            .map(|p| records[p].as_ref())
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "synthetic entity {entity_id} source record {index} is missing"
                ))
            })?;
        out.annotation_records
            .push(rows.row(record, entity_id.clone(), tag, Vec::new())?);
    }
    Ok(())
}

pub(super) fn emit_unknown_annotation_records_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    inputs: &AnnotationDenseInputs<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let AnnotationDenseInputs {
        view,
        reach,
        stream,
        format,
        ..
    } = *inputs;
    let rows = Rows { ctx, stream };
    for (pos, raw) in records.iter().enumerate() {
        if (reach.bits(view.canon_pos(pos)) & R_EMITTED_UNKNOWN) == 0 {
            continue;
        }
        let record = raw.as_ref();
        let id = unknown_record_id(record, format)?.into();
        out.annotation_records
            .push(rows.source_row(record, id, Vec::new())?);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
