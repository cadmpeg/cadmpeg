// SPDX-License-Identifier: Apache-2.0
//! Cross-section projection of `model` OM sketches and datum geometry onto
//! `feature_history` operations.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::{FinitePoint3, Tolerances};

use crate::container::{Container, EntryContent};
use crate::om::datum_csys::datum_csys_references;
use crate::om::model_objects::{
    common_frame_datum_reference_index, extract_datum_reference_index, parse_datum_axis,
    parse_datum_plane, parse_model_point, parse_sketch_from_tol_csys,
    point_feature_reference_index, scan_om_sections, ExtLinkTable, ModelObjectTable, OmSectionSpan,
    ResolvedSketch,
};

use super::feature_projection::DatumProjection;

const SHARED_ORIGIN_TOLERANCE: f64 = 1.0e-2;

/// Resolved `model`-section geometry keyed by the `feature_history` operation
/// label's absolute source offset (`FeatureOperationLabel.source_offset`).
#[derive(Debug, Default)]
pub(super) struct ModelProjection {
    pub(super) sketches: BTreeMap<u64, ResolvedSketch>,
    pub(super) datum_frames: BTreeMap<u64, FrameValue>,
    pub(super) datum_planes: BTreeMap<u64, PlaneValue>,
    pub(super) datum_axes: BTreeMap<u64, AxisValue>,
    pub(super) datum_points: BTreeMap<u64, FinitePoint3>,
}

impl ModelProjection {
    pub(super) fn build(container: &Container, tolerances: &Tolerances) -> Self {
        let mut projection = Self::default();
        let Ok(om_sections) = container.om_sections() else {
            return projection;
        };

        // Group framed OM spans and model object tables by part-payload entry.
        let mut spans_by_entry = BTreeMap::<u64, Vec<OmSectionSpan<'_>>>::new();
        let mut tables_by_entry = BTreeMap::<u64, Vec<ModelObjectTable<'_>>>::new();
        for entry in &container.entries {
            if entry.content() != EntryContent::PartPayload {
                continue;
            }
            let Some((entry_offset, payload)) = entry.payload_in(&container.data) else {
                continue;
            };
            let spans = scan_om_sections(payload, entry_offset);
            let tables = spans
                .iter()
                .copied()
                .filter_map(ModelObjectTable::parse)
                .collect::<Vec<_>>();
            spans_by_entry.insert(entry_offset, spans);
            tables_by_entry.insert(entry_offset, tables);
        }

        for (entry, section) in om_sections {
            let Some((entry_offset, _)) = entry.file_span() else {
                continue;
            };
            let Some(section_file_offset) =
                entry_offset.checked_add(cadmpeg_core::decode::u64_from_index(section.offset))
            else {
                continue;
            };
            let Some(span) = spans_by_entry
                .get(&entry_offset)
                .and_then(|spans| spans.iter().find(|s| s.file_offset == section_file_offset))
            else {
                continue;
            };
            let Some(tables) = tables_by_entry.get(&entry_offset) else {
                continue;
            };
            if tables.is_empty() {
                continue;
            }
            let Some(ext_links) = ExtLinkTable::parse(span.bytes) else {
                continue;
            };

            for (_ordinal, record) in section.operation_records_with_label_ordinals() {
                let Some(label_offset) = entry_offset.checked_add(
                    cadmpeg_core::decode::u64_from_index(record.label().header.end_offset()),
                ) else {
                    continue;
                };
                match record.label().value {
                    "SKETCH" => {
                        if let Some(sketch) = resolve_sketch(record, &ext_links, tables, tolerances)
                        {
                            projection.sketches.insert(label_offset, sketch);
                        }
                    }
                    "DATUM_CSYS" => {
                        if let Some(frame) =
                            resolve_datum_csys(record, &ext_links, tables, tolerances)
                        {
                            projection.datum_frames.insert(label_offset, frame);
                        }
                    }
                    "DATUM_PLANE" => {
                        if let Some(ref_idx) = common_frame_datum_reference_index(record.payload())
                        {
                            if let Some(plane) =
                                resolve_datum_plane(ref_idx, &ext_links, tables, tolerances)
                            {
                                projection.datum_planes.insert(label_offset, plane);
                            }
                        }
                    }
                    "EXTRACT_DATUM_PLANE" => {
                        if let Some(ref_idx) = extract_datum_reference_index(record.payload()) {
                            if let Some(plane) =
                                resolve_datum_plane(ref_idx, &ext_links, tables, tolerances)
                            {
                                projection.datum_planes.insert(label_offset, plane);
                            }
                        }
                    }
                    "DATUM_AXIS" => {
                        if let Some(ref_idx) = common_frame_datum_reference_index(record.payload())
                        {
                            if let Some(axis) =
                                resolve_datum_axis(ref_idx, &ext_links, tables, tolerances)
                            {
                                projection.datum_axes.insert(label_offset, axis);
                            }
                        }
                    }
                    "EXTRACT_DATUM_AXIS" => {
                        if let Some(ref_idx) = extract_datum_reference_index(record.payload()) {
                            if let Some(axis) =
                                resolve_datum_axis(ref_idx, &ext_links, tables, tolerances)
                            {
                                projection.datum_axes.insert(label_offset, axis);
                            }
                        }
                    }
                    "POINT" => {
                        if let Some(ref_idx) = point_feature_reference_index(record.payload()) {
                            if let Some(point) = resolve_point(ref_idx, &ext_links, tables) {
                                projection.datum_points.insert(label_offset, point);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        projection
    }

    pub(super) fn datum_for(&self, label_offset: u64) -> DatumProjection {
        DatumProjection {
            plane: self.datum_planes.get(&label_offset).cloned(),
            axis: self.datum_axes.get(&label_offset).cloned(),
            point: self.datum_points.get(&label_offset).copied(),
            frame: self.datum_frames.get(&label_offset).cloned(),
        }
    }
}

/// Resolves a unique match across candidate `ModelObjectTable`s for `oid`.
fn resolve_unique<T>(
    tables: &[ModelObjectTable<'_>],
    oid: u32,
    mut decode: impl FnMut(&ModelObjectTable<'_>, usize) -> Option<T>,
) -> Option<T> {
    let mut found = None;
    for table in tables {
        let Some(index) = table.index_by_oid(oid) else {
            continue;
        };
        if let Some(value) = decode(table, index) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

fn resolve_sketch(
    record: crate::om::operation_record::OperationRecord<'_>,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    tolerances: &Tolerances,
) -> Option<ResolvedSketch> {
    let field = crate::om::sketch_payload_references(record.payload_view())?;
    let (_, terminal) = field.into_positioned().last()?;
    let link = ext_links.get(terminal.token.value())?;
    resolve_unique(tables, link.object_id, |table, idx| {
        parse_sketch_from_tol_csys(table, idx, tolerances)
    })
}

fn resolve_datum_axis(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    tolerances: &Tolerances,
) -> Option<AxisValue> {
    let link = ext_links.get(ref_index)?;
    resolve_unique(tables, link.object_id, |table, idx| {
        let (bytes, _) = table.object(idx)?;
        parse_datum_axis(bytes, tolerances)
    })
}

fn resolve_datum_plane(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    let link = ext_links.get(ref_index)?;
    resolve_unique(tables, link.object_id, |table, idx| {
        parse_datum_plane(table, idx, tolerances)
    })
}

fn resolve_point(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
) -> Option<FinitePoint3> {
    let link = ext_links.get(ref_index)?;
    resolve_unique(tables, link.object_id, |table, idx| {
        let (bytes, _) = table.object(idx)?;
        parse_model_point(bytes)
    })
}

fn resolve_datum_csys(
    record: crate::om::operation_record::OperationRecord<'_>,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    tolerances: &Tolerances,
) -> Option<FrameValue> {
    let frame_refs = datum_csys_references(record.payload_view())?;
    let members = frame_refs.members();
    let x_axis = resolve_datum_axis(members[2].0.value(), ext_links, tables, tolerances)?;
    let y_axis = resolve_datum_axis(members[3].0.value(), ext_links, tables, tolerances)?;
    let z_axis = resolve_datum_axis(members[4].0.value(), ext_links, tables, tolerances)?;
    let origin = x_axis.origin.get();
    let y_orig = y_axis.origin.get();
    let z_orig = z_axis.origin.get();
    let dy = Vector3::new(
        y_orig.x - origin.x,
        y_orig.y - origin.y,
        y_orig.z - origin.z,
    );
    let dz = Vector3::new(
        z_orig.x - origin.x,
        z_orig.y - origin.y,
        z_orig.z - origin.z,
    );
    let origin_tol = tolerances.linear.get().max(SHARED_ORIGIN_TOLERANCE);
    if dy.dot(dy).sqrt() > origin_tol || dz.dot(dz).sqrt() > origin_tol {
        return None;
    }
    let frame = FrameValue {
        origin: x_axis.origin,
        x_axis: x_axis.direction,
        y_axis: y_axis.direction,
        z_axis: z_axis.direction,
    };
    frame.is_orthonormal(tolerances).then_some(frame)
}
