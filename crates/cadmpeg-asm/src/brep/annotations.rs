// SPDX-License-Identifier: Apache-2.0
//! Source locations for decoded and synthetic ASM entities.

use super::attributes::unknown_record_id;
use super::dense::{
    u32_to_usize, IdCache, ReachableBits, RecordKind, RecordTableView, R_EMITTED_ATTR,
    R_EMITTED_ENTITY, R_EMITTED_PROC_CURVE, R_EMITTED_PROC_SURF, R_EMITTED_UNKNOWN, R_RANGED_EDGE,
};
use super::{AsmBrep, Carriers};
use crate::ids::{brep_id, IdFormat};
use crate::sab::Record;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{AttributeId, Identity, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::StreamName;

use super::FastSet;

/// Provenance tag for a source record or a synthetic procedural entity.
#[derive(Debug)]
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
    /// BREP ZIP entry containing the source SAB record.
    pub stream: String,
    /// Byte offset in the decompressed ASM stream.
    pub offset: u64,
    /// Source SAB record name or synthetic annotation kind.
    pub tag: AnnotationTag,
    /// Serialized fields whose values were canonically derived.
    pub derived_fields: Vec<&'static str>,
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
    let mut last: Option<(&str, StreamHandle)> = None;
    for record in records {
        let stream = match &last {
            Some((name, handle)) if *name == record.stream => handle,
            _ => {
                let handle = StreamHandle::new(stream_name(&record.stream));
                &last.insert((&record.stream, handle)).1
            }
        };
        annotations.note(&record.id, stream, record.offset, Some(record.tag.as_str()));
        for field in &record.derived_fields {
            annotations.derived(&record.id, field)?;
        }
    }
    Ok(())
}

pub(super) struct AnnotationDenseInputs<'a> {
    pub(super) view: &'a RecordTableView,
    pub(super) reach: &'a ReachableBits,
    pub(super) carriers: &'a Carriers,
    pub(super) carrier_out_idx: &'a [u32],
    pub(super) stream: &'a str,
    pub(super) format: IdFormat,
}

/// The serialized fields of a carrier record of `kind` that its geometry states
/// after normalization, and that the record itself does not store.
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

/// Builds annotation rows of one stream. Each row copies the stream name, so
/// each row is charged.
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
            stream: self.stream.to_owned(),
            offset: cadmpeg_core::decode::u64_from_index(record.offset),
            tag,
            derived_fields,
        })
    }

    /// The row of a record under its own source name.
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
}

/// Emit annotation records mapping every emitted entity, attribute, unknown,
/// and synthetic procedural id back to its source record offset. With
/// `DERIVED_ONLY`, emit only the rows of entities that have derived fields.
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
        stream,
        format,
    } = *inputs;
    let rows = Rows { ctx, stream };
    let mut checked_heads = FastSet::default();
    for (pos, raw) in records.iter().enumerate() {
        let record = raw.as_ref();
        let kind = view.kinds[pos];
        // The other kinds name fixed heads, which are identity components.
        if kind == RecordKind::Other && !checked_heads.contains(record.head()) {
            unknown_record_id(record, format)?;
            checked_heads.insert(record.head());
        }

        let canon = view.canon_pos(pos);
        let bits = reach.bits(canon);
        if DERIVED_ONLY || (bits & R_EMITTED_ENTITY) != 0 {
            let mut derived_fields =
                derived_carrier_fields(kind, out, carrier_out_idx[canon]).to_vec();
            if kind.is_edge()
                && (bits & R_RANGED_EDGE) != 0
                && view
                    .ref_at(pos, record, 8)
                    .and_then(|curve| view.pos_of(curve))
                    .is_some_and(|curve| view.kinds[curve] == RecordKind::Ellipse)
            {
                derived_fields.push("carrier.param_range");
            }
            if !DERIVED_ONLY || !derived_fields.is_empty() {
                let id = id_cache.for_pos(canon, view.indices[pos]);
                out.annotation_records
                    .push(rows.source_row(record, id, derived_fields)?);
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
            out.annotation_records.push(rows.row(
                record,
                id,
                AnnotationTag::ProceduralCurve,
                Vec::new(),
            )?);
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

/// Emit only the annotation records of the unknown records of the decode.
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
