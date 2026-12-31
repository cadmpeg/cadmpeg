// SPDX-License-Identifier: Apache-2.0
//! Section sketch entity emission and placed section curves.

use super::super::feature_history::link::{
    section_entity_is_generated_profile, section_generated_profile_surface_kinds,
};
use super::super::native::annotate;
use super::super::sketch::geometry::{definition_saved_geometry, saved_profile_chains};
use super::super::sketch_ids::{
    sketch_entity_id, sketch_identity_scope, sketch_native_ref, sketch_point_ref,
    typed_sketch_section_curve_id,
};
use super::super::sweep::nurbs::saved_spline_sketch_geometry;
use super::super::sweep::surfaces::placed_section_geometry_curve;
use crate::container::ContainerScan;
use crate::decode::section::{SectionEntity, SectionGeometry, SectionUse};
use crate::decode::sketch_transfer::identity::{
    opaque_section_segment_identity_suffix, saved_section_entities, saved_section_entity_name,
    section_entity_identity_suffix, section_segment_identity_suffix, SavedSectionEntityName,
};
use crate::decode::sketch_transfer::loci::section_degenerate_axis_line;
use crate::decode::sketch_transfer::profiles::{DefinitionIncidence, SectionEntityIncidenceFamily};
use crate::decode::source_carriers::CarrierRecord;
use crate::feature::segment_rows::SegmentRows;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::{BTreeMap, BTreeSet};

fn admitted_endpoint_refs(sketch: &SketchId, points: impl IntoIterator<Item = u32>) -> Vec<String> {
    let mut references = Vec::new();
    for point in points {
        let reference = sketch_point_ref(sketch, point);
        references.push(reference);
    }
    references
}

fn native_section_geometry(kind: &str) -> Result<SectionGeometry, cadmpeg_core::CodecError> {
    let kind = kind.to_owned();
    Ok(SectionGeometry::Native {
        native_kind: cadmpeg_core::text::NonBlankString::new(kind)
            .ok_or_else(|| cadmpeg_core::CodecError::malformed("native_kind must not be empty"))?,
    })
}

fn copied_or_native_geometry(
    geometries: &BTreeMap<usize, SectionGeometry>,
    offset: usize,
    kind: &str,
) -> Result<SectionGeometry, cadmpeg_core::CodecError> {
    match geometries.get(&offset) {
        Some(geometry) => Ok(geometry.clone()),
        None => native_section_geometry(kind),
    }
}

fn push_section_entity(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &mut Vec<SectionEntity>,
    entity: SectionEntity,
) -> Result<(), cadmpeg_core::CodecError> {
    super::push_charged(ctx, entities, entity, "admit Creo model sketch_entities")
}

fn section_row_id(
    sketch_id: &SketchId,
    materialized: &BTreeSet<u32>,
    unique: bool,
    external_id: u32,
    suffix: impl std::fmt::Display,
) -> Option<SketchEntityId> {
    if unique && materialized.contains(&external_id) {
        return None;
    }
    sketch_entity_id(sketch_id, suffix)
}

struct SectionRow {
    offset: usize,
    note: &'static str,
    exactness: Exactness,
    id: SketchEntityId,
    geometry: SectionGeometry,
    construction: Option<bool>,
    endpoint_refs: Vec<String>,
}

fn push_section_row(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    annotations: &mut AnnotationBuilder,
    entities: &mut Vec<SectionEntity>,
    sketch_id: &SketchId,
    row: SectionRow,
) -> Result<(), cadmpeg_core::CodecError> {
    annotate(
        annotations,
        &row.id,
        "FeatDefs",
        cadmpeg_core::decode::u64_from_index(row.offset),
        row.note,
        row.exactness,
    )?;
    push_section_entity(
        ctx,
        entities,
        SectionEntity {
            id: row.id,
            geometry: row.geometry,
            construction: row.construction,
            endpoint_refs: row.endpoint_refs,
            native_ref: Some(sketch_native_ref(sketch_id)),
        },
    )
}

fn solved_or_native(
    solved: bool,
    solved_note: &'static str,
    native_note: &'static str,
) -> (&'static str, Exactness) {
    if solved {
        (solved_note, Exactness::Derived)
    } else {
        (native_note, Exactness::ByteExact)
    }
}

pub(super) struct SectionEntityTransfer<'a> {
    pub scan: &'a ContainerScan<'a>,
    pub ir: &'a mut CadIr,
    pub annotations: &'a mut AnnotationBuilder,
    pub definition: &'a crate::feature::definitions::FeatureDefinition,
    pub transform: Option<&'a crate::placement::FeatureSectionTransform>,
    pub sketch_id: &'a SketchId,
    pub segments: &'a [&'a crate::feature::definitions::FeatureSegment],
    pub unique_segment_ids: &'a BTreeSet<u32>,
    pub unique_saved_ids: &'a BTreeSet<u32>,
    pub ambiguous_segment_ids: &'a BTreeSet<u32>,
    pub complete_segment_table: bool,
    /// The circle that [`retained_table_circle_profile_source`] names.
    ///
    /// [`retained_table_circle_profile_source`]: super::super::feature_history::link::retained_table_circle_profile_source
    pub retained_circle_source: Option<u32>,
    pub segment_geometries: &'a BTreeMap<usize, Option<SectionGeometry>>,
    pub resolved_segment_geometries: &'a BTreeMap<usize, Option<SectionGeometry>>,
    pub circle_geometries: &'a BTreeMap<usize, SectionGeometry>,
    pub point_geometries: &'a BTreeMap<usize, SectionGeometry>,
    pub centered_line_geometries: &'a BTreeMap<usize, SectionGeometry>,
    pub reference_line_geometries: &'a BTreeMap<usize, SectionGeometry>,
    pub materialized_saved_section_external_ids: &'a BTreeSet<u32>,
    pub profiles: Vec<Vec<SectionUse>>,
    pub losses: &'a mut Vec<cadmpeg_ir::report::loss::LossNote>,
    pub source_carriers: &'a mut crate::decode::source_carriers::SourceUnitCarriers,
}

pub(super) struct SectionEntitiesOutput {
    pub entities: Vec<SectionEntity>,
    pub profiles: Vec<Vec<SectionUse>>,
    pub emitted_ids: BTreeSet<SketchEntityId>,
}

pub(super) fn transfer_section_entities(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transfer: SectionEntityTransfer<'_>,
) -> Result<SectionEntitiesOutput, cadmpeg_core::CodecError> {
    let SectionEntityTransfer {
        scan,
        ir,
        annotations,
        definition,
        transform,
        sketch_id,
        segments,
        unique_segment_ids,
        unique_saved_ids,
        ambiguous_segment_ids,
        complete_segment_table,
        retained_circle_source,
        segment_geometries,
        resolved_segment_geometries,
        circle_geometries,
        point_geometries,
        centered_line_geometries,
        reference_line_geometries,
        materialized_saved_section_external_ids,
        mut profiles,
        losses,
        source_carriers,
    } = transfer;
    let segment_geometry = |segment: &crate::feature::definitions::FeatureSegment| -> Result<Option<SectionGeometry>, cadmpeg_core::CodecError> {
        if let Some(geometry) = segment_geometries.get(&segment.offset).and_then(Option::as_ref) {
            return Ok(Some(geometry.clone()));
        }
        if section_degenerate_axis_line(definition, segment) {
            let kind = "line".to_owned();
            return Ok(Some(SectionGeometry::Native { native_kind: cadmpeg_core::text::NonBlankString::new(kind).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("native_kind must not be empty")
                })? }));
        }
        Ok(None)
    };
    let mut entities = Vec::new();
    for segment in segments {
        let Some(geometry) = segment_geometry(segment)? else {
            continue;
        };
        let suffix = section_segment_identity_suffix(unique_segment_ids, segment);
        let Some(id) = sketch_entity_id(sketch_id, &suffix) else {
            continue;
        };
        let note = match (&geometry, segment.kind) {
            (SectionGeometry::Native { native_kind }, _) if native_kind == "line" => {
                "section_degenerate_axis_line"
            }
            (SectionGeometry::ReferenceLine { .. }, _) => "solved_section_axis_reference_line",
            (_, crate::feature::definitions::FeatureSegmentKind::Line(_)) => "solved_section_line",
            (_, crate::feature::definitions::FeatureSegmentKind::Arc(_)) => "solved_section_arc",
            (_, crate::feature::definitions::FeatureSegmentKind::Point(_)) => {
                "solved_section_point"
            }
        };
        let exactness = if matches!(geometry, SectionGeometry::Native { .. }) {
            Exactness::ByteExact
        } else {
            Exactness::Derived
        };
        let construction = Some(segment.construction);
        let point_ids = segment.point_ids();
        let endpoints = match (&geometry, segment.kind) {
            (SectionGeometry::Native { native_kind }, _) if native_kind == "line" => {
                &point_ids[..1]
            }
            (SectionGeometry::ReferenceLine { .. }, _)
                if section_degenerate_axis_line(definition, segment) =>
            {
                &point_ids[..1]
            }
            (
                _,
                crate::feature::definitions::FeatureSegmentKind::Arc(_)
                | crate::feature::definitions::FeatureSegmentKind::Line(_),
            ) => &point_ids[..],
            (_, crate::feature::definitions::FeatureSegmentKind::Point(_)) => &point_ids[..1],
        };
        let endpoint_refs = admitted_endpoint_refs(sketch_id, endpoints.iter().copied());
        push_section_row(
            ctx,
            annotations,
            &mut entities,
            sketch_id,
            SectionRow {
                offset: segment.offset,
                note,
                exactness,
                id,
                geometry,
                construction,
                endpoint_refs,
            },
        )?;
    }
    for segment in segments.iter().filter(|segment| {
        !section_degenerate_axis_line(definition, segment)
            && segment_geometries
                .get(&segment.offset)
                .and_then(Option::as_ref)
                .is_none()
    }) {
        let suffix = section_segment_identity_suffix(unique_segment_ids, segment);
        let Some(id) = sketch_entity_id(sketch_id, &suffix) else {
            continue;
        };
        let point_ids = segment.point_ids();
        let endpoints = match segment.kind {
            crate::feature::definitions::FeatureSegmentKind::Arc(_)
                if segment.arc_orientation != Some(0) =>
            {
                &[][..]
            }
            crate::feature::definitions::FeatureSegmentKind::Arc(_)
            | crate::feature::definitions::FeatureSegmentKind::Line(_) => &point_ids[..],
            crate::feature::definitions::FeatureSegmentKind::Point(_) => &point_ids[..1],
        };
        let endpoint_refs = admitted_endpoint_refs(sketch_id, endpoints.iter().copied());
        let geometry = native_section_geometry(match segment.kind {
            crate::feature::definitions::FeatureSegmentKind::Line(_) => "line",
            crate::feature::definitions::FeatureSegmentKind::Arc(_) => "arc",
            crate::feature::definitions::FeatureSegmentKind::Point(_) => "point",
        })?;
        let construction = Some(segment.construction);
        push_section_row(
            ctx,
            annotations,
            &mut entities,
            sketch_id,
            SectionRow {
                offset: segment.offset,
                note: "unresolved_section_segment",
                exactness: Exactness::ByteExact,
                id,
                geometry,
                construction,
                endpoint_refs,
            },
        )?;
    }
    let emit_segment_row = |ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                            annotations: &mut AnnotationBuilder,
                            entities: &mut Vec<SectionEntity>,
                            offset,
                            external_id,
                            suffix: String,
                            geometry: SectionGeometry,
                            note,
                            exactness,
                            construction: bool,
                            endpoint_refs: Vec<String>|
     -> Result<(), cadmpeg_core::CodecError> {
        let unique = unique_segment_ids.contains(&external_id);
        let Some(id) = section_row_id(
            sketch_id,
            materialized_saved_section_external_ids,
            unique,
            external_id,
            suffix,
        ) else {
            return Ok(());
        };
        push_section_row(
            ctx,
            annotations,
            entities,
            sketch_id,
            SectionRow {
                offset,
                note,
                exactness,
                id,
                geometry,
                construction: Some(construction),
                endpoint_refs,
            },
        )
    };
    let row_suffix = |external_id, family, offset| {
        section_entity_identity_suffix(
            unique_segment_ids.contains(&external_id),
            external_id,
            offset,
            Some(family),
        )
    };
    let rows = definition.segments.iter().map(|table| &table.rows);
    for segment in rows.clone().flat_map(SegmentRows::circles) {
        let geometry = copied_or_native_geometry(circle_geometries, segment.offset, "circle")?;
        let (note, exactness) = solved_or_native(
            matches!(geometry, SectionGeometry::Circle { .. }),
            "solved_section_circle",
            "unresolved_section_circle",
        );
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "circle", segment.offset),
            geometry,
            note,
            exactness,
            segment.construction,
            Vec::new(),
        )?;
    }
    for segment in rows.clone().flat_map(SegmentRows::points) {
        let geometry = copied_or_native_geometry(point_geometries, segment.offset, "point")?;
        let (note, exactness) = solved_or_native(
            matches!(geometry, SectionGeometry::Point { .. }),
            "solved_section_point",
            "unresolved_section_point",
        );
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "point", segment.offset),
            geometry,
            note,
            exactness,
            segment.construction,
            admitted_endpoint_refs(sketch_id, [segment.point_id]),
        )?;
    }
    for segment in rows.clone().flat_map(SegmentRows::centered_lines) {
        let geometry = copied_or_native_geometry(centered_line_geometries, segment.offset, "line")?;
        let (note, exactness) = solved_or_native(
            matches!(geometry, SectionGeometry::Line { .. }),
            "solved_section_centered_line",
            "unresolved_section_centered_line",
        );
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "centered_line", segment.offset),
            geometry,
            note,
            exactness,
            segment.construction,
            admitted_endpoint_refs(sketch_id, [0, 1]),
        )?;
    }
    for segment in rows.clone().flat_map(SegmentRows::reference_lines) {
        let geometry =
            copied_or_native_geometry(reference_line_geometries, segment.offset, "reference_line")?;
        let (note, exactness) = solved_or_native(
            matches!(geometry, SectionGeometry::ReferenceLine { .. }),
            "solved_section_reference_line",
            "unresolved_section_reference_line",
        );
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "reference_line", segment.offset),
            geometry,
            note,
            exactness,
            segment.construction,
            admitted_endpoint_refs(sketch_id, segment.point_ids.into_iter().flatten()),
        )?;
    }
    for segment in rows.clone().flat_map(SegmentRows::bounded_curves) {
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "bounded_curve", segment.offset),
            native_section_geometry("bounded_curve")?,
            "unresolved_section_bounded_curve",
            Exactness::ByteExact,
            segment.construction,
            admitted_endpoint_refs(sketch_id, segment.point_ids),
        )?;
    }
    for segment in rows.clone().flat_map(SegmentRows::conics) {
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            row_suffix(segment.external_id, "conic", segment.offset),
            native_section_geometry("conic")?,
            "unresolved_section_conic",
            Exactness::ByteExact,
            segment.construction,
            Vec::new(),
        )?;
    }
    let incidence = DefinitionIncidence::new(definition);
    for segment in rows.flat_map(SegmentRows::opaque) {
        let unique = unique_segment_ids.contains(&segment.external_id);
        let owned_conic =
            complete_segment_table && unique && incidence.has_conic_owner(segment.external_id);
        let kind = unique
            .then(|| incidence.unique_family(definition, segment.external_id))
            .flatten();
        let static_kind = match kind {
            Some(SectionEntityIncidenceFamily::Point) => Some("point"),
            Some(SectionEntityIncidenceFamily::BoundedCurve) => Some("bounded_curve"),
            Some(SectionEntityIncidenceFamily::LineOrArc) => Some("line_or_arc"),
            Some(SectionEntityIncidenceFamily::Line) => Some("line"),
            Some(SectionEntityIncidenceFamily::Arc) => Some("arc"),
            Some(SectionEntityIncidenceFamily::Circular) => Some("circle"),
            _ => None,
        };
        let geometry = if owned_conic {
            native_section_geometry("conic")?
        } else if let Some(kind) = static_kind {
            native_section_geometry(kind)?
        } else {
            let kind = format!("segment_type:{}", segment.kind);
            SectionGeometry::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new(kind).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("native_kind must not be empty")
                })?,
            }
        };
        emit_segment_row(
            ctx,
            annotations,
            &mut entities,
            segment.offset,
            segment.external_id,
            opaque_section_segment_identity_suffix(unique_segment_ids, segment),
            geometry,
            "opaque_section_segment",
            Exactness::ByteExact,
            segment.construction,
            Vec::new(),
        )?;
    }
    let mut emitted_entity_ids: BTreeSet<SketchEntityId> =
        entities.iter().map(|entity| entity.id.clone()).collect();
    let mut saved_section_geometries = Vec::new();
    let mut generated_saved_geometries = Vec::new();
    let saved_name = |saved| {
        saved_section_entity_name(
            definition,
            sketch_id,
            saved,
            unique_saved_ids,
            ambiguous_segment_ids,
        )
    };
    let saved_class = |external_id: Option<u32>| {
        let row = definition.segments.as_ref()?.rows.get(external_id?)?;
        Some(row.construction())
    };
    for saved in saved_section_entities(definition) {
        let Some((internal_id, geometry, offset)) = definition_saved_geometry(definition, saved)
        else {
            // An arc with a segment row is already in the sketch, drawn or
            // reported as unresolved there.
            let in_sketch =
                saved_name(saved).is_some_and(|name| emitted_entity_ids.contains(&name.id));
            if !in_sketch
                && matches!(
                    saved,
                    crate::feature::definitions::FeatureSavedEntity::Arc(_)
                )
            {
                losses.push(
                    crate::loss::CreoLossCode::SectionSegmentGeometryUnresolved
                        .note(format!(
                            "Sketch {sketch_id} retains an unread saved arc at offset {}",
                            crate::feature::definitions::saved_entity_offset(saved)
                        ))
                        .with_entity(sketch_id.as_str()),
                );
            }
            continue;
        };
        let Some(SavedSectionEntityName {
            id: entity_id,
            suffix,
            external_id,
            ..
        }) = saved_name(saved)
        else {
            continue;
        };
        if emitted_entity_ids.contains(&entity_id) {
            continue;
        }
        let generated = external_id
            .filter(|_| saved_class(external_id) != Some(true))
            .is_some_and(|external_id| {
                section_generated_profile_surface_kinds(&geometry).is_some_and(|expected_kinds| {
                    section_entity_is_generated_profile(
                        complete_segment_table,
                        definition.identity.owner_feature_id(),
                        external_id,
                        expected_kinds,
                        &scan.features.entity_tables,
                        &scan.surfaces.rows,
                    )
                }) || matches!(geometry, SectionGeometry::Circle { .. })
                    && retained_circle_source == Some(external_id)
            });
        let Some(curve_id) = typed_sketch_section_curve_id(sketch_id, &suffix) else {
            continue;
        };
        annotate(
            annotations,
            &entity_id,
            "FeatDefs",
            cadmpeg_core::decode::u64_from_index(offset),
            "saved_section_entity",
            Exactness::Derived,
        )?;
        if let Some(external_id) = external_id.filter(|_| generated) {
            let copied = geometry.clone();
            generated_saved_geometries.push((external_id, copied));
        }
        let native_ref = format!(
            "{}:saved_entity#{internal_id}",
            sketch_native_ref(sketch_id)
        );
        let entity = SectionEntity {
            id: entity_id,
            geometry: geometry.clone(),
            construction: saved_class(external_id),
            endpoint_refs: Vec::new(),
            native_ref: Some(native_ref),
        };
        emitted_entity_ids.insert(entity.id.clone());
        push_section_entity(ctx, &mut entities, entity)?;
        saved_section_geometries.push((internal_id, external_id, geometry, offset, curve_id));
    }
    for saved in saved_section_entities(definition) {
        let crate::feature::definitions::FeatureSavedEntity::Spline(spline) = saved else {
            continue;
        };
        let geometry = match saved_spline_sketch_geometry(ctx, spline)? {
            Ok(geometry) => geometry,
            Err(reason) => {
                super::super::sweep::surfaces::push_saved_spline_loss(
                    losses,
                    spline,
                    format_args!(
                        "forms no sketch geometry for feature {}: {reason}",
                        definition.identity.id()
                    ),
                );
                continue;
            }
        };
        let Some(SavedSectionEntityName {
            id: entity_id,
            external_id,
            ..
        }) = saved_name(saved)
        else {
            continue;
        };
        let generated = external_id
            .filter(|_| saved_class(external_id) != Some(true))
            .is_some_and(|external_id| {
                let Some(expected_kinds) = section_generated_profile_surface_kinds(&geometry)
                else {
                    return false;
                };
                section_entity_is_generated_profile(
                    complete_segment_table,
                    definition.identity.owner_feature_id(),
                    external_id,
                    expected_kinds,
                    &scan.features.entity_tables,
                    &scan.surfaces.rows,
                )
            });
        if emitted_entity_ids.contains(&entity_id) {
            continue;
        }
        annotate(
            annotations,
            &entity_id,
            "FeatDefs",
            cadmpeg_core::decode::u64_from_index(spline.offset),
            "saved_interpolation_spline",
            Exactness::Derived,
        )?;
        let record = match spline.entity_id.filter(|id| unique_saved_ids.contains(id)) {
            Some(id) => id.to_string(),
            None => format!("saved:offset:{}", spline.offset),
        };
        let native_ref = format!("{}:saved_spline#{record}", sketch_native_ref(sketch_id));
        let entity = SectionEntity {
            id: entity_id,
            geometry: geometry.clone(),
            construction: saved_class(external_id),
            endpoint_refs: Vec::new(),
            native_ref: Some(native_ref),
        };
        emitted_entity_ids.insert(entity.id.clone());
        push_section_entity(ctx, &mut entities, entity)?;
        if let Some(external_id) = external_id.filter(|_| generated) {
            generated_saved_geometries.push((external_id, geometry));
        }
    }
    for saved in saved_section_entities(definition) {
        let Some(name) = saved_name(saved) else {
            continue;
        };
        if !emitted_entity_ids.insert(name.id.clone()) {
            continue;
        }
        push_section_row(
            ctx,
            annotations,
            &mut entities,
            sketch_id,
            SectionRow {
                offset: name.offset,
                note: "unresolved_saved_section_entity",
                exactness: Exactness::ByteExact,
                id: name.id,
                geometry: native_section_geometry(&format!("saved_{}", name.kind.name()))?,
                construction: saved_class(name.external_id),
                endpoint_refs: Vec::new(),
            },
        )?;
    }
    let saved_profiles = saved_profile_chains(sketch_id, &generated_saved_geometries);
    profiles.extend(saved_profiles);
    if let Some(transform) = transform {
        let scope = sketch_identity_scope(sketch_id);
        let mut place = |geometry: &SectionGeometry,
                         id: CurveId,
                         offset: usize,
                         note: &'static str,
                         source: std::fmt::Arguments<'_>|
         -> Result<(), cadmpeg_core::CodecError> {
            let Some(geometry) = placed_section_geometry_curve(transform, geometry) else {
                return Ok(());
            };
            source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: "FeatDefs",
                    offset,
                    tag: note,
                    object: source,
                },
            )?;
            Ok(())
        };
        let segment_curves = segments.iter().filter_map(|segment| {
            let geometry = resolved_segment_geometries
                .get(&segment.offset)
                .and_then(Option::as_ref)
                .or_else(|| {
                    segment_geometries
                        .get(&segment.offset)
                        .and_then(Option::as_ref)
                        .filter(|geometry| {
                            matches!(geometry, SectionGeometry::ReferenceLine { .. })
                        })
                })?;
            let suffix = section_segment_identity_suffix(unique_segment_ids, segment);
            Some((geometry, suffix, segment.offset, "placed_section_curve"))
        });
        let circle_curves = definition
            .segments
            .iter()
            .flat_map(|segments| segments.rows.circles())
            .filter_map(|segment| {
                let geometry = circle_geometries.get(&segment.offset)?;
                let suffix = section_entity_identity_suffix(
                    unique_segment_ids.contains(&segment.external_id),
                    segment.external_id,
                    segment.offset,
                    Some("circle"),
                );
                Some((geometry, suffix, segment.offset, "placed_section_circle"))
            });
        let centered_line_curves = definition
            .segments
            .iter()
            .flat_map(|segments| segments.rows.centered_lines())
            .filter_map(|segment| {
                let geometry = centered_line_geometries.get(&segment.offset)?;
                let suffix = section_entity_identity_suffix(
                    unique_segment_ids.contains(&segment.external_id),
                    segment.external_id,
                    segment.offset,
                    Some("centered_line"),
                );
                Some((geometry, suffix, segment.offset, "placed_section_line"))
            });
        for (geometry, suffix, offset, note) in segment_curves
            .chain(circle_curves)
            .chain(centered_line_curves)
        {
            let Some(id) = typed_sketch_section_curve_id(sketch_id, &suffix) else {
                continue;
            };
            place(
                geometry,
                id,
                offset,
                note,
                format_args!("FeatDefs:section#{scope}:{suffix}"),
            )?;
        }
        for (internal_id, external_id, geometry, offset, id) in saved_section_geometries {
            let note = "placed_saved_section_curve";
            match external_id {
                Some(external_id) => place(
                    &geometry,
                    id,
                    offset,
                    note,
                    format_args!("FeatDefs:section#{scope}:{external_id}"),
                )?,
                None => place(
                    &geometry,
                    id,
                    offset,
                    note,
                    format_args!("FeatDefs:saved_entity#{internal_id}"),
                )?,
            }
        }
    } else if definition.section_3d.is_some()
        && (resolved_segment_geometries.values().any(|geometry| {
            matches!(
                geometry,
                Some(
                    SectionGeometry::Line { .. }
                        | SectionGeometry::ReferenceLine { .. }
                        | SectionGeometry::Arc { .. }
                        | SectionGeometry::Circle { .. }
                )
            )
        }) || segment_geometries
            .values()
            .any(|geometry| matches!(geometry, Some(SectionGeometry::ReferenceLine { .. })))
            || !circle_geometries.is_empty()
            || !centered_line_geometries.is_empty()
            || saved_section_geometries
                .iter()
                .any(|(_, _, geometry, _, _)| {
                    matches!(
                        geometry,
                        SectionGeometry::Line { .. }
                            | SectionGeometry::ReferenceLine { .. }
                            | SectionGeometry::Arc { .. }
                            | SectionGeometry::Circle { .. }
                    )
                }))
    {
        losses.push(crate::loss::CreoLossCode::SectionSegmentGeometryUnresolved.note(format!(
            "Sketch {sketch_id} has no resolved section placement; its local geometry remains in the sketch and its model-space section curves are unresolved"
        )).with_entity(sketch_id.as_str()));
    }
    let usable = entities
        .iter()
        .filter(|entity| {
            entity.construction != Some(true)
                && !matches!(entity.geometry, SectionGeometry::ReferenceLine { .. })
        })
        .map(|entity| &entity.id)
        .collect::<BTreeSet<_>>();
    profiles.retain(|profile| {
        profile
            .iter()
            .all(|entity_use| usable.contains(&entity_use.entity))
    });
    Ok(SectionEntitiesOutput {
        entities,
        profiles,
        emitted_ids: emitted_entity_ids,
    })
}
