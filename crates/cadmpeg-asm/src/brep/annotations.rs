// SPDX-License-Identifier: Apache-2.0
//! Source locations for decoded and synthetic ASM entities.

use super::attributes::unknown_record_id;
use super::geometry::is_edge_record;
use super::{id, AsmBrep, Carriers};
use crate::ids::{brep_id, IdFormat};
use crate::sab::Record;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{AttributeId, Identity, ProceduralCurveId, ProceduralSurfaceId};
use std::collections::HashMap;

use super::{FastMap, FastSet};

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

/// Emit annotation records mapping every emitted entity, attribute, unknown,
/// and synthetic procedural id back to its source record offset.
pub(super) fn emit_annotation_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[Record],
    by_index: &HashMap<i64, &Record>,
    carriers: &Carriers,
    stream: &str,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    // Each record copies the stream name, so each copy is charged.
    let stream_copy = || -> Result<String, cadmpeg_core::CodecError> {
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(stream.len()),
            "ASM annotation stream",
        )?;
        Ok(stream.to_owned())
    };
    let curve_geometries = out
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect::<FastMap<_, _>>();
    let surface_geometries = out
        .surfaces
        .iter()
        .map(|surface| (surface.id.as_str(), &surface.geometry))
        .collect::<FastMap<_, _>>();
    let ranged_edges = out
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_some())
        .map(|edge| edge.id.as_str())
        .collect::<FastSet<_>>();
    let emitted_ids = out
        .bodies
        .iter()
        .map(|entity| entity.id.as_str())
        .chain(out.regions.iter().map(|entity| entity.id.as_str()))
        .chain(out.shells.iter().map(|entity| entity.id.as_str()))
        .chain(out.faces.iter().map(|entity| entity.id.as_str()))
        .chain(out.loops.iter().map(|entity| entity.id.as_str()))
        .chain(out.coedges.iter().map(|entity| entity.id.as_str()))
        .chain(out.edges.iter().map(|entity| entity.id.as_str()))
        .chain(out.vertices.iter().map(|entity| entity.id.as_str()))
        .chain(out.points.iter().map(|entity| entity.id.as_str()))
        .chain(out.surfaces.iter().map(|entity| entity.id.as_str()))
        .chain(out.curves.iter().map(|entity| entity.id.as_str()))
        .chain(out.pcurves.iter().map(|entity| entity.id.as_str()))
        .collect::<FastSet<_>>();
    let attribute_ids = out
        .attributes
        .iter()
        .map(|attribute| attribute.id.as_str())
        .collect::<FastSet<_>>();
    let unknown_ids = out
        .unknowns
        .iter()
        .map(|unknown| unknown.id().as_str())
        .collect::<FastSet<_>>();
    let procedural_ids = out
        .procedural_surfaces
        .iter()
        .map(|(_, entity)| entity.id.as_str())
        .chain(
            out.procedural_curves
                .iter()
                .map(|(_, entity)| entity.id.as_str()),
        )
        .collect::<FastSet<_>>();
    for record in records {
        let entity_id = id(
            format,
            i64::try_from(record.index).map_err(|_| {
                cadmpeg_core::CodecError::malformed("ASM record index exceeds the i64 range")
            })?,
        );
        if emitted_ids.contains(entity_id.as_str()) {
            let mut derived_fields = Vec::new();
            match record.head() {
                "plane"
                    if matches!(
                        surface_geometries.get(entity_id.as_str()),
                        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)))
                    ) =>
                {
                    derived_fields.extend(["geometry.value.normal", "geometry.value.u_axis"]);
                }
                "cone"
                    if matches!(
                        surface_geometries.get(entity_id.as_str()),
                        Some(SurfaceGeometry::Solved(
                            SolvedSurfaceGeometry::Cone(_) | SolvedSurfaceGeometry::Cylinder(_)
                        ))
                    ) =>
                {
                    derived_fields.extend(["geometry.value.axis", "geometry.value.ref_direction"]);
                }
                "sphere"
                    if matches!(
                        surface_geometries.get(entity_id.as_str()),
                        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)))
                    ) =>
                {
                    derived_fields.extend(["geometry.value.axis", "geometry.value.ref_direction"]);
                }
                "torus"
                    if matches!(
                        surface_geometries.get(entity_id.as_str()),
                        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)))
                    ) =>
                {
                    derived_fields.extend(["geometry.value.axis", "geometry.value.ref_direction"]);
                }
                "straight"
                    if matches!(
                        curve_geometries.get(entity_id.as_str()),
                        Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_)))
                    ) =>
                {
                    derived_fields.push("geometry.value.direction");
                }
                "ellipse" => match curve_geometries.get(entity_id.as_str()) {
                    Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))) => {
                        derived_fields
                            .extend(["geometry.value.axis", "geometry.value.ref_direction"]);
                    }
                    Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))) => {
                        derived_fields
                            .extend(["geometry.value.axis", "geometry.value.major_direction"]);
                    }
                    _ => {}
                },
                _ => {}
            }
            if is_edge_record(record) && ranged_edges.contains(entity_id.as_str()) {
                if let Some(curve) = record
                    .ref_at(8)
                    .and_then(|reference| by_index.get(&reference))
                {
                    if curve.head() == "ellipse" {
                        derived_fields.push("carrier.param_range");
                    }
                }
            }

            out.annotation_records.push(AnnotationRecord {
                id: entity_id,
                stream: stream_copy()?,
                offset: cadmpeg_core::decode::u64_from_index(record.offset),
                tag: AnnotationTag::Record(record.name.clone()),
                derived_fields,
            });
        }
        let attribute_id = brep_id!(format, AttributeId, "attribute", record.index);
        if attribute_ids.contains(attribute_id.as_str()) {
            out.annotation_records.push(AnnotationRecord {
                id: attribute_id.into(),
                stream: stream_copy()?,
                offset: cadmpeg_core::decode::u64_from_index(record.offset),
                tag: AnnotationTag::Record(record.name.clone()),
                derived_fields: Vec::new(),
            });
        }
        let unknown_id = unknown_record_id(record, format)?;
        if unknown_ids.contains(unknown_id.as_str()) {
            out.annotation_records.push(AnnotationRecord {
                id: unknown_id.into(),
                stream: stream_copy()?,
                offset: cadmpeg_core::decode::u64_from_index(record.offset),
                tag: AnnotationTag::Record(record.name.clone()),
                derived_fields: Vec::new(),
            });
        }
        for (synthetic_id, tag) in [
            (
                Identity::from(brep_id!(
                    format,
                    ProceduralSurfaceId,
                    "procedural_surface",
                    record.index
                )),
                AnnotationTag::ProceduralSurface,
            ),
            (
                Identity::from(brep_id!(
                    format,
                    ProceduralCurveId,
                    "procedural_curve",
                    record.index
                )),
                AnnotationTag::ProceduralCurve,
            ),
        ] {
            if procedural_ids.contains(synthetic_id.as_str()) {
                out.annotation_records.push(AnnotationRecord {
                    id: synthetic_id,
                    stream: stream_copy()?,
                    offset: cadmpeg_core::decode::u64_from_index(record.offset),
                    tag,
                    derived_fields: Vec::new(),
                });
            }
        }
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
        let record = by_index.get(index).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "synthetic entity {entity_id} source record {index} is missing"
            ))
        })?;

        out.annotation_records.push(AnnotationRecord {
            id: entity_id.clone(),
            stream: stream_copy()?,
            offset: cadmpeg_core::decode::u64_from_index(record.offset),
            tag,
            derived_fields: Vec::new(),
        });
    }
    Ok(())
}

/// Charges what [`emit_annotation_records`] charges, in as many charges,
/// and keeps no annotation record.
pub(super) fn charge_annotation_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[Record],
    by_index: &HashMap<i64, &Record>,
    carriers: &Carriers,
    stream: &str,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let Some(count) = annotation_count(out, records, by_index, carriers, format) else {
        emit_annotation_records(ctx, out, records, by_index, carriers, stream, format)?;
        out.annotation_records.clear();
        return Ok(());
    };
    let bytes = cadmpeg_core::decode::u64_from_index(stream.len());
    for _ in 0..count {
        ctx.retain_bytes(bytes, "ASM annotation stream")?;
    }
    Ok(())
}

/// Charges what [`emit_annotation_records`] charges, in as many charges, and
/// keeps, in the order it builds them, only its annotation records whose id
/// names an unknown record of `out`.
pub(super) fn emit_unknown_annotation_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[Record],
    by_index: &HashMap<i64, &Record>,
    carriers: &Carriers,
    stream: &str,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let sourced = annotation_count(out, records, by_index, carriers, format)
        .zip(unknown_sources(out, by_index, carriers, format));
    let Some((count, sources)) = sourced else {
        let built = out.annotation_records.len();
        emit_annotation_records(ctx, out, records, by_index, carriers, stream, format)?;
        let unknowns = out
            .unknowns
            .iter()
            .map(|unknown| unknown.id().as_str())
            .collect::<FastSet<_>>();
        let mut position = 0;
        out.annotation_records.retain(|annotation| {
            position += 1;
            position <= built || unknowns.contains(annotation.id.as_str())
        });
        return Ok(());
    };
    let bytes = cadmpeg_core::decode::u64_from_index(stream.len());
    for _ in 0..count {
        ctx.retain_bytes(bytes, "ASM annotation stream")?;
    }
    for record in records {
        let Ok(index) = i64::try_from(record.index) else {
            continue;
        };
        if !sources.contains(&index) {
            continue;
        }
        out.annotation_records.push(AnnotationRecord {
            id: unknown_record_id(record, format)?.into(),
            stream: stream.to_owned(),
            offset: cadmpeg_core::decode::u64_from_index(record.offset),
            tag: AnnotationTag::Record(record.name.clone()),
            derived_fields: Vec::new(),
        });
    }
    Ok(())
}

/// The indices of the records whose unknown-record id names an unknown record
/// of `out`. `None` where an unknown record's id could equal the id of
/// another annotation that [`emit_annotation_records`] builds, or where the
/// id of a matched record does not read back.
fn unknown_sources(
    out: &AsmBrep,
    by_index: &HashMap<i64, &Record>,
    carriers: &Carriers,
    format: IdFormat,
) -> Option<FastSet<i64>> {
    let prefixes = [
        IdPrefix::of(id(format, 0).as_str())?,
        IdPrefix::of(brep_id!(format, AttributeId, "attribute", 0_i64).as_str())?,
        IdPrefix::of(
            Identity::from(brep_id!(
                format,
                ProceduralSurfaceId,
                "procedural_surface",
                0_i64
            ))
            .as_str(),
        )?,
        IdPrefix::of(
            Identity::from(brep_id!(
                format,
                ProceduralCurveId,
                "procedural_curve",
                0_i64
            ))
            .as_str(),
        )?,
    ];
    let unknowns = out
        .unknowns
        .iter()
        .map(|unknown| unknown.id().as_str())
        .collect::<FastSet<_>>();
    let synthetic = carriers
        .procedural_support_sources
        .iter()
        .map(|(_, id)| id.as_ref())
        .chain(
            carriers
                .procedural_curve_child_sources
                .iter()
                .map(|(_, id)| id.as_ref()),
        );
    for id in synthetic {
        if unknowns.contains(id.as_str()) {
            return None;
        }
    }
    let namespace = format!("{format}:brep:");
    let mut sources = FastSet::default();
    for &unknown in &unknowns {
        if prefixes
            .iter()
            .any(|prefix| prefix.index(unknown).is_some())
        {
            return None;
        }
        let Some((kind, key)) = unknown
            .strip_prefix(namespace.as_str())
            .and_then(|rest| rest.rsplit_once('#'))
        else {
            continue;
        };
        let Some(index) = canonical_index(key) else {
            continue;
        };
        let Some(record) = by_index.get(&index) else {
            continue;
        };
        let head = if record.head().is_empty() {
            "untyped-record"
        } else {
            record.head()
        };
        if head != kind {
            continue;
        }
        if unknown_record_id(record, format).ok()?.as_str() != unknown {
            return None;
        }
        sources.insert(index);
    }
    Some(sources)
}

/// The number of records [`emit_annotation_records`] builds, read from the
/// ids `out` holds. `None` where that decode can fail before it builds them
/// all: a record head that is no identity component, a synthetic entity
/// whose source record is missing, or two records with one index.
fn annotation_count(
    out: &AsmBrep,
    records: &[Record],
    by_index: &HashMap<i64, &Record>,
    carriers: &Carriers,
    format: IdFormat,
) -> Option<usize> {
    if by_index.len() != records.len() {
        return None;
    }
    let mut heads = FastMap::default();
    for record in records {
        if !*heads
            .entry(record.head())
            .or_insert_with(|| unknown_record_id(record, format).is_ok())
        {
            return None;
        }
    }
    let synthetic =
        carriers.procedural_support_sources.len() + carriers.procedural_curve_child_sources.len();
    if carriers
        .procedural_support_sources
        .iter()
        .map(|(index, _)| index)
        .chain(
            carriers
                .procedural_curve_child_sources
                .iter()
                .map(|(index, _)| index),
        )
        .any(|index| !by_index.contains_key(index))
    {
        return None;
    }
    let entity = IdPrefix::of(id(format, 0).as_str())?;
    let attribute = IdPrefix::of(brep_id!(format, AttributeId, "attribute", 0_i64).as_str())?;
    let surface = IdPrefix::of(
        Identity::from(brep_id!(
            format,
            ProceduralSurfaceId,
            "procedural_surface",
            0_i64
        ))
        .as_str(),
    )?;
    let curve = IdPrefix::of(
        Identity::from(brep_id!(
            format,
            ProceduralCurveId,
            "procedural_curve",
            0_i64
        ))
        .as_str(),
    )?;
    let namespace = format!("{format}:brep:");
    let mut annotated = FastSet::default();
    for entity_id in out
        .bodies
        .iter()
        .map(|entity| entity.id.as_str())
        .chain(out.regions.iter().map(|entity| entity.id.as_str()))
        .chain(out.shells.iter().map(|entity| entity.id.as_str()))
        .chain(out.faces.iter().map(|entity| entity.id.as_str()))
        .chain(out.loops.iter().map(|entity| entity.id.as_str()))
        .chain(out.coedges.iter().map(|entity| entity.id.as_str()))
        .chain(out.edges.iter().map(|entity| entity.id.as_str()))
        .chain(out.vertices.iter().map(|entity| entity.id.as_str()))
        .chain(out.points.iter().map(|entity| entity.id.as_str()))
        .chain(out.surfaces.iter().map(|entity| entity.id.as_str()))
        .chain(out.curves.iter().map(|entity| entity.id.as_str()))
        .chain(out.pcurves.iter().map(|entity| entity.id.as_str()))
    {
        if let Some(index) = entity.index(entity_id) {
            annotated.insert((AnnotationKind::Entity, index));
        }
    }
    for attribute_id in out.attributes.iter().map(|entry| entry.id.as_str()) {
        if let Some(index) = attribute.index(attribute_id) {
            annotated.insert((AnnotationKind::Attribute, index));
        }
    }
    for unknown in &out.unknowns {
        let Some((kind, key)) = unknown
            .id()
            .as_str()
            .strip_prefix(namespace.as_str())
            .and_then(|rest| rest.rsplit_once('#'))
        else {
            continue;
        };
        let Some(index) = canonical_index(key) else {
            continue;
        };
        let head = by_index.get(&index).map(|record| record.head());
        if head.map(|head| {
            if head.is_empty() {
                "untyped-record"
            } else {
                head
            }
        }) == Some(kind)
        {
            annotated.insert((AnnotationKind::Unknown, index));
        }
    }
    for procedural_id in out
        .procedural_surfaces
        .iter()
        .map(|(_, entity)| entity.id.as_str())
        .chain(
            out.procedural_curves
                .iter()
                .map(|(_, entity)| entity.id.as_str()),
        )
    {
        if let Some(index) = surface.index(procedural_id) {
            annotated.insert((AnnotationKind::ProceduralSurface, index));
        } else if let Some(index) = curve.index(procedural_id) {
            annotated.insert((AnnotationKind::ProceduralCurve, index));
        }
    }
    Some(
        annotated
            .iter()
            .filter(|(_, index)| by_index.contains_key(index))
            .count()
            + synthetic,
    )
}

/// The id kinds that [`emit_annotation_records`] mints for each record.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum AnnotationKind {
    Entity,
    Attribute,
    Unknown,
    ProceduralSurface,
    ProceduralCurve,
}

/// The text before the record index of one id kind.
struct IdPrefix(String);

impl IdPrefix {
    /// The prefix of `minted`, the id of record `0`.
    fn of(minted: &str) -> Option<Self> {
        minted
            .strip_suffix('0')
            .map(|prefix| Self(prefix.to_owned()))
    }

    /// The record index whose id of this kind is `id`.
    fn index(&self, id: &str) -> Option<i64> {
        canonical_index(id.strip_prefix(self.0.as_str())?)
    }
}

/// The index whose decimal text is `key`.
fn canonical_index(key: &str) -> Option<i64> {
    let canonical = key.bytes().all(|byte| byte.is_ascii_digit())
        && !key.is_empty()
        && (key == "0" || !key.starts_with('0'));
    canonical.then(|| key.parse().ok()).flatten()
}

#[cfg(test)]
mod tests;
