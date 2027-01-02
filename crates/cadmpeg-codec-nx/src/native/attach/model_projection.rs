// SPDX-License-Identifier: Apache-2.0
//! Cross-section projection of `model` and `expressions` OM records onto
//! `feature_history` operations.

use cadmpeg_core::collections::insert_consistent;
use std::collections::BTreeMap;
use std::rc::Rc;

use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::units::Tolerances;

use crate::container::{Container, EntryContent};
use crate::om::class_fields::SectionClasses;
use crate::om::datum_csys::datum_csys_references;
use crate::om::datum_definitions::extrudes::{extrude_operands, ExtrudeOperands};
use crate::om::datum_definitions::{
    datum_definitions, DatumDefinition, DatumSections, ModelSection, ModelSections,
};
use crate::om::feature_constructions::{
    parse_blend_construction, parse_block_construction, parse_chamfer_construction,
    parse_cylinder_construction, parse_draft_construction, parse_extrude_construction,
    parse_hole_construction, parse_mirror_construction, parse_pattern_construction,
    parse_revolve_construction, parse_shell_construction, parse_sphere_construction,
    parse_thicken_construction, parse_tube_construction, ResolvedBlend, ResolvedBlock,
    ResolvedChamfer, ResolvedCylinder, ResolvedDraft, ResolvedExtrude, ResolvedHole,
    ResolvedMirror, ResolvedPattern, ResolvedRevolve, ResolvedShell, ResolvedSphere,
    ResolvedThicken, ResolvedTube,
};
use crate::om::model_objects::{
    common_frame_datum_reference_index, extract_datum_reference_index, parse_datum_axis,
    parse_datum_csys_object, parse_datum_plane, parse_model_point, parse_sketch_from_new_sketch,
    point_feature_reference_index, resolve_unique_model, scan_om_sections, ExpressionObjectTable,
    ExtLinkTable, ModelObjectTable, OmSectionSpan, ResolvedSketch,
};
use crate::om::model_views::{first_layout_cache, model_views, ModelViews};

use super::feature_projection::DatumProjection;

const SHARED_ORIGIN_TOLERANCE: f64 = 1.0e-2;

/// What the operands of an `EXTRUDE` refer to.
#[derive(Debug, Clone)]
pub(super) struct ExtrudeSource {
    pub(super) operands: ExtrudeOperands,
    /// The label offset of each operation of the history.
    pub(super) operations: Rc<[Option<u64>]>,
}

/// What constructs a `DATUM_CSYS` or a `DATUM_PLANE`.
#[derive(Debug, Clone)]
pub(super) struct DatumSource {
    pub(super) definition: DatumDefinition,
    /// The label offset of each operation of the history.
    pub(super) operations: Rc<[Option<u64>]>,
}

/// Resolved cross-section OM geometry and feature constructions keyed by the
/// `feature_history` operation label's absolute source offset
/// (`FeatureOperationLabel.source_offset`).
#[derive(Debug, Default)]
pub(super) struct ModelProjection {
    pub(super) sketches: BTreeMap<u64, ResolvedSketch>,
    pub(super) datum_frames: BTreeMap<u64, FrameValue>,
    pub(super) datum_planes: BTreeMap<u64, PlaneValue>,
    pub(super) datum_axes: BTreeMap<u64, AxisValue>,
    pub(super) datum_points: BTreeMap<u64, FinitePoint3>,
    pub(super) datum_definitions: BTreeMap<u64, DatumSource>,
    pub(super) extrudes: BTreeMap<u64, ResolvedExtrude>,
    pub(super) extrude_operands: BTreeMap<u64, ExtrudeSource>,
    pub(super) revolves: BTreeMap<u64, ResolvedRevolve>,
    pub(super) tubes: BTreeMap<u64, ResolvedTube>,
    pub(super) blends: BTreeMap<u64, ResolvedBlend>,
    pub(super) chamfers: BTreeMap<u64, ResolvedChamfer>,
    pub(super) shells: BTreeMap<u64, ResolvedShell>,
    pub(super) drafts: BTreeMap<u64, ResolvedDraft>,
    pub(super) mirrors: BTreeMap<u64, ResolvedMirror>,
    pub(super) cylinders: BTreeMap<u64, ResolvedCylinder>,
    pub(super) spheres: BTreeMap<u64, ResolvedSphere>,
    pub(super) blocks: BTreeMap<u64, ResolvedBlock>,
    pub(super) thickens: BTreeMap<u64, ResolvedThicken>,
    pub(super) holes: BTreeMap<u64, ResolvedHole>,
    pub(super) patterns: BTreeMap<u64, ResolvedPattern>,
    /// The views of each `model` section.
    pub(super) views: Vec<ModelViews>,
}

impl ModelProjection {
    pub(super) fn build(container: &Container, tolerances: &Tolerances, length_scale: f64) -> Self {
        let mut projection = Self::default();
        let Ok(om_sections) = container.om_sections() else {
            return projection;
        };

        // Group framed OM spans, model object tables, and expression object
        // tables by part-payload entry.
        let mut spans_by_entry = BTreeMap::<u64, Vec<OmSectionSpan<'_>>>::new();
        let mut model_tables_by_entry = BTreeMap::<u64, Vec<ModelObjectTable<'_>>>::new();
        let mut exp_tables_by_entry = BTreeMap::<u64, Vec<ExpressionObjectTable<'_>>>::new();
        for entry in &container.entries {
            if entry.content() != EntryContent::PartPayload {
                continue;
            }
            let Some((entry_offset, payload)) = entry.payload_in(&container.data) else {
                continue;
            };
            let spans = scan_om_sections(payload, entry_offset);
            let model_tables = spans
                .iter()
                .copied()
                .filter_map(ModelObjectTable::parse)
                .collect::<Vec<_>>();
            let exp_tables = spans
                .iter()
                .copied()
                .filter_map(ExpressionObjectTable::parse)
                .collect::<Vec<_>>();
            spans_by_entry.insert(entry_offset, spans);
            model_tables_by_entry.insert(entry_offset, model_tables);
            exp_tables_by_entry.insert(entry_offset, exp_tables);
        }

        // The caches of the layouts have no object ID, so the first one ends the
        // objects whose IDs are known.
        for (entry, section) in &om_sections {
            let table = entry.file_span().and_then(|(entry_offset, _)| {
                let place = crate::om::checked_relocate(entry_offset, section.offset)?;
                model_tables_by_entry
                    .get_mut(&entry_offset)?
                    .iter_mut()
                    .find(|table| table.section_file_offset() == place)
            });
            if let Some(table) = table {
                if let Some(cache) = first_layout_cache(table, &section.types) {
                    table.set_first_cache(cache);
                }
            }
        }

        let spans = spans_by_entry.values().flatten();
        let section_bytes = spans
            .map(|span| (span.file_offset, span.bytes))
            .collect::<BTreeMap<_, _>>();
        let section_classes = om_sections
            .iter()
            .filter_map(|(entry, section)| {
                let (entry_offset, _) = entry.file_span()?;
                let place = crate::om::checked_relocate(entry_offset, section.offset)?;
                let bytes = section_bytes.get(&place)?;
                Some((place, SectionClasses::of(section, bytes)?))
            })
            .collect::<BTreeMap<_, _>>();
        let mut models_by_entry = BTreeMap::new();

        for (entry, section) in &om_sections {
            let Some((entry_offset, _)) = entry.file_span() else {
                continue;
            };
            let Some(section_file_offset) =
                crate::om::checked_relocate(entry_offset, section.offset)
            else {
                continue;
            };
            let Some(span) = spans_by_entry
                .get(&entry_offset)
                .and_then(|spans| spans.iter().find(|s| s.file_offset == section_file_offset))
            else {
                continue;
            };
            let Some(tables) = model_tables_by_entry.get(&entry_offset) else {
                continue;
            };
            let table = tables
                .iter()
                .find(|table| table.section_file_offset() == section_file_offset);
            projection.views.extend(model_views(table, &section.types));
            let exp_tables = exp_tables_by_entry
                .get(&entry_offset)
                .map_or([].as_slice(), Vec::as_slice);
            if tables.is_empty() && exp_tables.is_empty() {
                continue;
            }
            let Some(ext_links) = ExtLinkTable::parse(span.bytes) else {
                continue;
            };

            let records = section.operation_records_with_label_ordinals();

            // Pass 1: resolve sketches first so curve OIDs map back to owning
            // sketch label offsets for EXTRUDE and SWP104 profile links.
            let mut curve_oid_to_sketch = BTreeMap::<u32, Option<u64>>::new();
            for &(_ordinal, record) in &records {
                if record.label().value != "SKETCH" {
                    continue;
                }
                let Some(label_offset) =
                    crate::om::checked_relocate(entry_offset, record.label().header.end_offset())
                else {
                    continue;
                };
                if let Some((new_sketch_oid, sketch)) =
                    resolve_sketch(record, &ext_links, tables, length_scale, tolerances)
                {
                    let mut note_owner = |oid: u32| {
                        insert_consistent(&mut curve_oid_to_sketch, oid, label_offset);
                    };
                    note_owner(new_sketch_oid);
                    for entity in &sketch.entities {
                        note_owner(entity.object_id);
                    }
                    projection.sketches.insert(label_offset, sketch);
                }
            }
            let unique_curve_owners = curve_oid_to_sketch
                .into_iter()
                .filter_map(|(oid, owner)| owner.map(|offset| (oid, offset)))
                .collect::<BTreeMap<_, _>>();

            if let Some(history_classes) = section_classes.get(&section_file_offset) {
                let models = models_by_entry.entry(entry_offset).or_insert_with(|| {
                    let models = tables.iter().filter_map(|table| {
                        let place = table.section_file_offset();
                        Some(ModelSection {
                            table,
                            classes: section_classes.get(&place)?,
                            links: ExtLinkTable::parse(section_bytes.get(&place)?),
                        })
                    });
                    ModelSections::new(models.collect(), exp_tables)
                });
                let sections = DatumSections {
                    history: span.bytes,
                    history_classes,
                    links: &ext_links,
                    models,
                    length_scale,
                };
                projection.datum_definitions.extend(datum_sources(
                    &sections,
                    section,
                    entry_offset,
                ));
            }

            let history_classes = section_classes.get(&section_file_offset);
            let models = models_by_entry.get(&entry_offset);
            if let (Some(history_classes), Some(models)) = (history_classes, models) {
                let sections = DatumSections {
                    history: span.bytes,
                    history_classes,
                    links: &ext_links,
                    models,
                    length_scale,
                };
                let sources = extrude_sources(&sections, section, entry_offset);
                projection.extrude_operands.extend(sources);
            }

            // Pass 2: resolve datums and feature constructions.
            for (_ordinal, record) in records {
                let Some(label_offset) =
                    crate::om::checked_relocate(entry_offset, record.label().header.end_offset())
                else {
                    continue;
                };
                match record.label().value {
                    "DATUM_CSYS" => {
                        if let Some(frame) =
                            resolve_datum_csys(record, &ext_links, tables, length_scale, tolerances)
                        {
                            projection.datum_frames.insert(label_offset, frame);
                        }
                    }
                    "DATUM_PLANE" => {
                        if let Some(ref_idx) = common_frame_datum_reference_index(record.payload())
                        {
                            if let Some(plane) = resolve_datum_plane(
                                ref_idx,
                                &ext_links,
                                tables,
                                length_scale,
                                tolerances,
                            ) {
                                projection.datum_planes.insert(label_offset, plane);
                            }
                        }
                    }
                    "EXTRACT_DATUM_PLANE" => {
                        if let Some(ref_idx) = extract_datum_reference_index(record.payload()) {
                            if let Some(plane) = resolve_datum_plane(
                                ref_idx,
                                &ext_links,
                                tables,
                                length_scale,
                                tolerances,
                            ) {
                                projection.datum_planes.insert(label_offset, plane);
                            }
                        }
                    }
                    "DATUM_AXIS" => {
                        if let Some(ref_idx) = common_frame_datum_reference_index(record.payload())
                        {
                            if let Some(axis) = resolve_datum_axis(
                                ref_idx,
                                &ext_links,
                                tables,
                                length_scale,
                                tolerances,
                            ) {
                                projection.datum_axes.insert(label_offset, axis);
                            }
                        }
                    }
                    "EXTRACT_DATUM_AXIS" => {
                        if let Some(ref_idx) = extract_datum_reference_index(record.payload()) {
                            if let Some(axis) = resolve_datum_axis(
                                ref_idx,
                                &ext_links,
                                tables,
                                length_scale,
                                tolerances,
                            ) {
                                projection.datum_axes.insert(label_offset, axis);
                            }
                        }
                    }
                    "POINT" => {
                        if let Some(ref_idx) = point_feature_reference_index(record.payload()) {
                            if let Some(point) =
                                resolve_point(ref_idx, &ext_links, tables, length_scale)
                            {
                                projection.datum_points.insert(label_offset, point);
                            }
                        }
                    }
                    "EXTRUDE" => {
                        let resolved = parse_extrude_construction(
                            record.payload(),
                            &section.types,
                            &ext_links,
                            tables,
                            exp_tables,
                            &unique_curve_owners,
                        );
                        if !resolved.is_empty() {
                            projection.extrudes.insert(label_offset, resolved);
                        }
                    }
                    "SWP104" => {
                        if let Some(tube) = parse_tube_construction(
                            record.payload(),
                            &section.types,
                            &ext_links,
                            exp_tables,
                        ) {
                            projection.tubes.insert(label_offset, tube);
                        } else {
                            let resolved = parse_revolve_construction(
                                record.payload(),
                                &ext_links,
                                tables,
                                exp_tables,
                                &unique_curve_owners,
                                length_scale,
                            );
                            if !resolved.is_empty() {
                                projection.revolves.insert(label_offset, resolved);
                            }
                        }
                    }
                    "BLEND" => {
                        if let Some(blend) =
                            parse_blend_construction(record.payload(), &ext_links, exp_tables)
                        {
                            projection.blends.insert(label_offset, blend);
                        }
                    }
                    "CHAMFER" => {
                        if let Some(chamfer) =
                            parse_chamfer_construction(record.payload(), &ext_links, exp_tables)
                        {
                            projection.chamfers.insert(label_offset, chamfer);
                        }
                    }
                    "SHELL" => {
                        if let Some(shell) =
                            parse_shell_construction(record.payload(), &ext_links, exp_tables)
                        {
                            projection.shells.insert(label_offset, shell);
                        }
                    }
                    "DRAFT" => {
                        let draft = parse_draft_construction(
                            record.payload(),
                            &ext_links,
                            tables,
                            exp_tables,
                            length_scale,
                            tolerances,
                        );
                        if !draft.is_empty() {
                            projection.drafts.insert(label_offset, draft);
                        }
                    }
                    "Mirror Feature" => {
                        if let Some(mirror) = parse_mirror_construction(
                            record.payload(),
                            &ext_links,
                            tables,
                            length_scale,
                            tolerances,
                        ) {
                            projection.mirrors.insert(label_offset, mirror);
                        }
                    }
                    "CYLINDER" => {
                        if let Some(cyl) =
                            parse_cylinder_construction(record.payload(), &ext_links, exp_tables)
                        {
                            projection.cylinders.insert(label_offset, cyl);
                        }
                    }
                    "SPHERE" => {
                        if let Some(sphere) = parse_sphere_construction(
                            record.payload(),
                            &ext_links,
                            exp_tables,
                            length_scale,
                        ) {
                            projection.spheres.insert(label_offset, sphere);
                        }
                    }
                    "BLOCK" => {
                        if let Some(block) = parse_block_construction(
                            record.payload(),
                            &ext_links,
                            exp_tables,
                            length_scale,
                            tolerances,
                        ) {
                            projection.blocks.insert(label_offset, block);
                        }
                    }
                    "THICKEN_SHEET" => {
                        if let Some(thicken) =
                            parse_thicken_construction(record.payload(), &ext_links, exp_tables)
                        {
                            projection.thickens.insert(label_offset, thicken);
                        }
                    }
                    "SIMPLE HOLE" | "HOLE PACKAGE" | "CBORE_HOLE" | "CSUNK_HOLE" => {
                        if let Some(hole) = parse_hole_construction(
                            record.payload(),
                            record.label().value,
                            &ext_links,
                            tables,
                            exp_tables,
                            length_scale,
                        ) {
                            projection.holes.insert(label_offset, hole);
                        }
                    }
                    "Pattern Feature" | "Pattern Geometry" => {
                        if let Some(pattern) = parse_pattern_construction(
                            record.payload(),
                            &ext_links,
                            tables,
                            exp_tables,
                            length_scale,
                        ) {
                            projection.patterns.insert(label_offset, pattern);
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

/// What constructs each datum of a feature history, by the offset of its label.
fn datum_sources(
    sections: &DatumSections<'_, '_>,
    section: &crate::om::Section<'_>,
    entry_offset: u64,
) -> Vec<(u64, DatumSource)> {
    let operations = section
        .operation_records_with_label_ordinals()
        .into_iter()
        .filter_map(|(_, record)| {
            let header = record.label().header.end_offset();
            let label = crate::om::checked_relocate(entry_offset, header);
            let place = header.checked_sub(section.offset)?;
            Some((label, (place, record.payload_view())))
        });
    let (labels, operations): (Vec<_>, Vec<_>) = operations.unzip();
    let labels: Rc<[Option<u64>]> = Rc::from(labels);
    datum_definitions(sections, &operations)
        .into_iter()
        .enumerate()
        .filter_map(|(place, definition)| {
            let source = DatumSource {
                definition: definition?,
                operations: Rc::clone(&labels),
            };
            Some(((*labels.get(place)?)?, source))
        })
        .collect()
}

fn resolve_linked<T>(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    decode: impl FnMut(&ModelObjectTable<'_>, usize) -> Option<T>,
) -> Option<T> {
    let link = ext_links.get(ref_index)?;
    resolve_unique_model(tables, link.object_id, decode)
}

fn resolve_linked_bytes<T>(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    mut decode: impl FnMut(&[u8]) -> Option<T>,
) -> Option<T> {
    resolve_linked(ref_index, ext_links, tables, |table, idx| {
        let (bytes, _) = table.object(idx)?;
        decode(bytes)
    })
}

fn resolve_sketch(
    record: crate::om::operation_record::OperationRecord<'_>,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<(u32, ResolvedSketch)> {
    let field = crate::om::sketch_payload_references(record.payload_view())?;
    let (_, terminal) = field.into_positioned().last()?;
    let link = ext_links.get(terminal.token.value())?;
    let sketch = resolve_unique_model(tables, link.object_id, |table, idx| {
        parse_sketch_from_new_sketch(table, idx, length_scale, tolerances)
    })?;
    Some((link.object_id, sketch))
}

fn resolve_datum_axis(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<AxisValue> {
    resolve_linked_bytes(ref_index, ext_links, tables, |bytes| {
        parse_datum_axis(bytes, length_scale, tolerances)
    })
}

fn resolve_datum_plane(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    resolve_linked(ref_index, ext_links, tables, |table, idx| {
        parse_datum_plane(table, idx, length_scale, tolerances)
    })
}

fn resolve_point(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
) -> Option<FinitePoint3> {
    resolve_linked_bytes(ref_index, ext_links, tables, |bytes| {
        parse_model_point(bytes, length_scale)
    })
}

fn resolve_csys_object(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<FrameValue> {
    resolve_linked(ref_index, ext_links, tables, |table, idx| {
        parse_datum_csys_object(table, idx, length_scale, tolerances)
    })
}

fn resolve_datum_csys(
    record: crate::om::operation_record::OperationRecord<'_>,
    ext_links: &ExtLinkTable,
    tables: &[ModelObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<FrameValue> {
    let frame_refs = datum_csys_references(record.payload_view())?;
    let members = frame_refs.members();
    // Prefer the double-precision `UGS::CSYS` object in slot 0 or slot 1 when
    // present; fall back to the three axis objects in slots 2, 3, and 4.
    if let Some(frame) = resolve_csys_object(
        members[0].0.value(),
        ext_links,
        tables,
        length_scale,
        tolerances,
    )
    .or_else(|| {
        resolve_csys_object(
            members[1].0.value(),
            ext_links,
            tables,
            length_scale,
            tolerances,
        )
    }) {
        return Some(frame);
    }
    let x_axis = resolve_datum_axis(
        members[2].0.value(),
        ext_links,
        tables,
        length_scale,
        tolerances,
    )?;
    let y_axis = resolve_datum_axis(
        members[3].0.value(),
        ext_links,
        tables,
        length_scale,
        tolerances,
    )?;
    let z_axis = resolve_datum_axis(
        members[4].0.value(),
        ext_links,
        tables,
        length_scale,
        tolerances,
    )?;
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

/// What the operands of each `EXTRUDE` of a feature history refer to, by the
/// offset of its label.
fn extrude_sources(
    sections: &DatumSections<'_, '_>,
    section: &crate::om::Section<'_>,
    entry_offset: u64,
) -> Vec<(u64, ExtrudeSource)> {
    let (labels, operations): (Vec<_>, Vec<_>) = section
        .operation_records_with_label_ordinals()
        .into_iter()
        .filter_map(|(_, record)| {
            let header = record.label().header.end_offset();
            let label = crate::om::checked_relocate(entry_offset, header);
            let place = header.checked_sub(section.offset)?;
            Some((label, (place, record.payload_view())))
        })
        .unzip();
    let labels: Rc<[Option<u64>]> = Rc::from(labels);
    let operands = extrude_operands(sections, &operations);
    let sources = labels.iter().zip(operands).filter_map(|(label, operands)| {
        let source = ExtrudeSource {
            operands: operands?,
            operations: Rc::clone(&labels),
        };
        Some(((*label)?, source))
    });
    sources.collect()
}
