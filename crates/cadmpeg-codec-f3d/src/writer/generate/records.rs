// SPDX-License-Identifier: Apache-2.0
//! Bulkstream and sketch/design record encoders for source-less generation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::push_lp_text;
use cadmpeg_f3d_native::records::{
    recipes::ConstructionRecipeKind,
    references::{PersistentReference, PersistentReferenceKind},
    sketch_geometry::{curves_by_record, SketchCurveGeometry, SketchPointRecordForm, SketchText},
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CoedgeId;
use cadmpeg_ir::index::records::TopologyRecords;

use super::{
    design::frames::DesignRecords,
    design::shapes::{ParameterShape, SketchPointShape, SketchRelationShape},
    index::NativeGenerationIndex,
    metastream::{GeneratedMetaStream, SegmentHeader},
    native_bytes::{native_f64, native_i64, native_ref},
    native_geometry::native_nurbs_curve,
    presentation::GeneratedDesignRegistry,
};
use crate::writer::primitives::{native_bool, sketch_curve_scalars};
use cadmpeg_asm::units::LEN_TO_MM;
use cadmpeg_f3d_native::native::F3dNative;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(in crate::writer::generate) struct EncodedDesignBulkStream {
    pub(super) bytes: Vec<u8>,
    pub(super) primary_records: Vec<crate::metastream::RecordIndexEntry>,
    pub(super) without_primary: BTreeSet<u64>,
}

impl EncodedDesignBulkStream {
    fn written(&self) -> BTreeSet<u64> {
        self.primary_records
            .iter()
            .map(|record| record.entity_id)
            .chain(self.without_primary.iter().copied())
            .collect()
    }
}

#[derive(Default)]
pub(in crate::writer::generate) struct ParameterRecords {
    pub(in crate::writer::generate) bytes: Vec<u8>,
    pub(in crate::writer::generate) indices: Vec<u32>,
}

pub(super) fn tolerant_coedge_range(
    index: &NativeGenerationIndex<'_>,
    coedge: &CoedgeId,
) -> Option<[f64; 2]> {
    index
        .tolerant_coedges
        .get(coedge.as_str())
        .map(|parameters| parameters.parameter_range.get())
}

pub(super) fn native_tolerant_coedge_extension(
    records: &mut Vec<u8>,
    topology: &TopologyRecords<'_>,
    index: &NativeGenerationIndex<'_>,
    coedge: &CoedgeId,
) -> Result<(), CodecError> {
    let parameters = index.tolerant_coedges.get(coedge.as_str()).copied();
    match parameters.map(|parameters| (&parameters.extension, parameters.parameter_range)) {
        None | Some((cadmpeg_asm::brep::records::TolerantCoedgeExtension::None {}, _)) => {
            native_ref(records, -1);
            native_i64(records, 0);
            native_i64(records, 0);
            Ok(())
        }
        Some((
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field,
            },
            _,
        )) => {
            native_ref(records, -1);
            native_i64(records, 0);
            native_i64(records, trailing_field.unwrap_or(0));
            Ok(())
        }
        Some((
            cadmpeg_asm::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed,
                parameter_range,
                trailing_field,
                ..
            },
            record_range,
        )) => {
            let model_coedge = topology
                .coedges(coedge.as_str())
                .ok_or_else(|| CodecError::malformed(format_args!("missing coedge {coedge}")))?;
            let use_curve = model_coedge.use_curve.as_ref().ok_or_else(|| {
                CodecError::malformed(format_args!("tolerant coedge {coedge} has no use curve"))
            })?;
            let curve = topology.curves(use_curve.curve.as_str()).ok_or_else(|| {
                CodecError::malformed(format_args!("missing use curve {}", use_curve.curve))
            })?;
            let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.geometry.solved() else {
                return Err(CodecError::NotImplemented(format!(
                    "source-less F3D tolerant coedge {coedge} requires a NURBS use curve"
                )));
            };
            let written_range = if super::preconditions::reads_as_use_curve_range(
                (*parameter_range).unwrap_or(record_range),
                curve,
                use_curve.parameter_range,
            ) {
                (*parameter_range).map(cadmpeg_ir::scalar::FiniteVector::get)
            } else {
                Some(use_curve.parameter_range.endpoints())
            };
            let mut native_curve = curve.clone();
            if *curve_reversed {
                native_curve.reverse_parameterization();
            }
            native_ref(records, -1);
            native_i64(records, 1);
            records.push(native_bool(*curve_reversed));
            records.push(0x0f);
            native_nurbs_curve(records, &native_curve)?;
            records.push(0x10);
            if let Some([start, end]) = written_range {
                records.push(0x0a);
                native_f64(records, start);
                records.push(0x0a);
                native_f64(records, end);
            } else {
                records.extend_from_slice(&[0x0b, 0x0b]);
            }
            native_i64(records, trailing_field.unwrap_or(0));
            Ok(())
        }
        _ => Err(CodecError::NotImplemented(format!(
            "source-less F3D cannot serialize nonempty tolerant-coedge extension for {coedge}"
        ))),
    }
}

pub(super) fn member_run_loss(native: &F3dNative) -> Option<cadmpeg_ir::report::loss::LossNote> {
    cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
        "F3D",
        "writes these sketch headers without their member run: the written header form stores the reference list and the base-record slot",
        native
            .design_entity_headers
            .iter()
            .filter(|header| header.member_values().next().is_some())
            .map(|header| header.id.clone()),
    )
}

pub(super) fn encode_design_bulkstream(
    target: &CadIr,
    native: &F3dNative,
    registry: &GeneratedDesignRegistry,
    parameters: ParameterRecords,
    neutral: Option<&super::design::frames::DesignRecords>,
) -> Result<Option<EncodedDesignBulkStream>, CodecError> {
    let has_body_visibility = target
        .geometry
        .bodies
        .iter()
        .any(|body| body.visible.is_some());
    if neutral.is_none()
        && native.design_parameters.is_empty()
        && parameters.bytes.is_empty()
        && native.construction_recipes.is_empty()
        && native.persistent_references.is_empty()
        && native.lost_edge_references.is_empty()
        && native.design_body_members.is_empty()
        && native.design_entity_headers.is_empty()
        && native.design_record_headers.is_empty()
        && native.design_face_source_groups.is_empty()
        && native.sketch_points.is_empty()
        && native.sketch_curve_identities.is_empty()
        && native.sketch_relations.is_empty()
        && native.sketch_texts.is_empty()
        && !has_body_visibility
    {
        return Ok(None);
    }

    let mut without_primary = parameters
        .indices
        .into_iter()
        .map(u64::from)
        .collect::<BTreeSet<_>>();
    let mut out = DesignRecords::default();
    for reference in standalone_references(native)? {
        out.raw(persistent_reference_name(reference.kind))
            .u32(2)
            .u32(14)
            .zeros(14)
            .lp_ascii("IntrinsicMetaTypeuint64")?
            .u64(reference.value);
    }
    for (ordinal, reference) in native.lost_edge_references.iter().enumerate() {
        if let Some(previous) = ordinal
            .checked_sub(1)
            .and_then(|ordinal| native.lost_edge_references.get(ordinal))
        {
            if previous.next_class_tag != reference.class_tag
                || previous.next_record_index != reference.record_index
            {
                return Err(CodecError::malformed(format_args!(
                    "F3D lost-edge record {} does not continue the preceding indexed run",
                    reference.id
                )));
            }
        } else {
            out.lp_ascii(reference.class_tag.as_str())?
                .u32(reference.record_index);
            without_primary.insert(u64::from(reference.record_index));
        }
        out.zeros(14)
            .lp_ascii("EDGE_REFERENCE_LOST")?
            .lp_ascii(reference.next_class_tag.as_str())?
            .u32(reference.next_record_index);
        without_primary.insert(u64::from(reference.next_record_index));
    }
    out.raw(&parameters.bytes);
    for recipe in &native.construction_recipes {
        if let Some(design) = &recipe.design {
            let design_id = &design.id.value;
            if design_id.len() != 3 || !design_id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(CodecError::NotImplemented(format!(
                    "source-less Design recipe id must be three ASCII digits: {design_id}"
                )));
            }
            out.lp_ascii(design_id)?;
        } else {
            out.zeros(7);
        }
        let Some(record_index) = recipe.record_index else {
            return Err(CodecError::NotImplemented(
                "source-less F3D construction recipe states no record index".into(),
            ));
        };
        without_primary.insert(u64::from(record_index.value.cast_unsigned()));
        out.zeros(4)
            .u32(record_index.value.cast_unsigned())
            .zeros(8)
            .lp_ascii(construction_recipe_name(recipe.kind))?
            .u64(u64::MAX);
        for value in [2i32, 0, -1, 1, -1] {
            out.u32(value.cast_unsigned());
        }
    }
    if !native.design_body_members.is_empty() {
        out.lp_ascii("BodiesRoot")?
            .zeros(2)
            .lp_ascii("BodiesRoot")?
            .count(native.design_body_members.len(), "Design body member")?;
        for member in &native.design_body_members {
            out.byte(1).u64(member.entity_suffix).u16(member.flags);
        }
        out.byte(0);
    }
    let own = super::preconditions::own_record_headers(native);
    for header in native
        .design_record_headers
        .iter()
        .filter(|header| !own.contains(header.id.as_str()))
    {
        out.lp_ascii(header.class_tag.as_str())?
            .u32(header.record_index);
        without_primary.insert(u64::from(header.record_index));
    }
    if let Some(body_map) = &registry.body_map {
        out.record(&body_map.class_tag, body_map.record_index)
            .zeros(crate::design::body::GENERATED_BODY_MAP_ZERO_PREFIX_LEN)
            .count(body_map.entries.as_map().len(), "Design body map entry")?;
        for (&body_key, &entity_suffix) in body_map.entries.as_map() {
            out.u64(body_key).u64(entity_suffix);
        }
        out.zeros(12).lp_utf16("BREP.generated.smbh")?;
    }
    encode_browser_nodes(&mut out, registry)?;
    if let Some(records) = neutral {
        let base = out.bytes.len();
        out.primaries.extend(
            records
                .primaries
                .iter()
                .map(|&(record_index, offset)| {
                    let offset = base.checked_add(offset).ok_or_else(|| {
                        CodecError::NotImplemented(
                            "Design bulk record offset overflows usize".into(),
                        )
                    })?;
                    Ok((record_index, offset))
                })
                .collect::<Result<Vec<_>, CodecError>>()?,
        );
        without_primary.extend(
            records
                .secondaries
                .iter()
                .map(|&(record_index, _)| u64::from(record_index)),
        );
        out.raw(&records.bytes);
    }
    for header in &native.design_entity_headers {
        let suffix = header.entity_id.suffix();
        out.primaries.push((suffix, out.bytes.len()));
        out.lp_ascii(header.class_tag.as_str())?
            .u64(suffix)
            .zeros(5)
            .byte(u8::from(header.optional_slot_present))
            .zeros(if header.optional_slot_present { 4 } else { 0 })
            .lp_utf16(header.entity_id.as_str())?;
        if header.in_sketch_module() {
            match header
                .sketch_references()
                .and_then(|list| list.record_reference)
            {
                Some(record_reference) => out.u32(record_reference).zeros(4),
                None => out.u64(u64::MAX),
            }
            .byte(1)
            .references(
                &header.reference_values().copied().collect::<Vec<_>>(),
                "Design sketch header reference",
            )?;
        }
    }
    let curves = curves_by_record(&native.sketch_curve_identities);
    for point in &native.sketch_points {
        point
            .validate_for_write(&curves)
            .map_err(CodecError::Malformed)?;
        let expected = crate::design::decode::sketch::SKETCH_POINT_COMPANION_TYPE;
        let mut companion_types = registry
            .types
            .iter()
            .enumerate()
            .filter(|(_, design_type)| {
                design_type.is_type(expected.0)
                    && design_type.version == expected.1
                    && design_type.module == expected.2
                    && design_type
                        .entity_ids
                        .contains(&u64::from(point.paired_reference))
            });
        let companion_type_ordinal = companion_types
            .next()
            .map(|(ordinal, _)| ordinal)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "generated sketch point {} has no registered companion type",
                    point.id
                ))
            })?;
        if companion_types.next().is_some() {
            return Err(CodecError::malformed(format_args!(
                "generated sketch point {} has multiple registered companion types",
                point.id
            )));
        }
        let companion_class_tag = super::presentation::dynamic_class_tag(companion_type_ordinal)?;
        encode_sketch_point(&mut out, point)?;
        let companion = point.companion();
        out.sketch_point_companion(
            &companion_class_tag,
            point.paired_reference,
            companion.prefix_present_zero,
            companion.incident_curves,
            point.record_index,
        )?;
    }
    let curve_base_version = registry.sketch_curve_base_version().unwrap_or(9);
    for curve in &native.sketch_curve_identities {
        encode_sketch_curve_identity(&mut out, curve, curve_base_version)?;
    }
    for text in &native.sketch_texts {
        out.primaries
            .push((u64::from(text.record_index), out.bytes.len()));
        out.raw(sketch_text_bytes(text)?);
    }
    for relation in &native.sketch_relations {
        encode_sketch_relation(&mut out, relation)?;
    }
    Ok(Some(EncodedDesignBulkStream {
        primary_records: out
            .primaries
            .iter()
            .map(|&(entity_id, offset)| primary_record(entity_id, offset))
            .collect(),
        bytes: out.bytes,
        without_primary,
    }))
}

pub(super) fn primary_record(
    entity_id: u64,
    bulk_offset: usize,
) -> crate::metastream::RecordIndexEntry {
    crate::metastream::RecordIndexEntry {
        entity_id,
        bulk_offset: u64_from_index(bulk_offset),
    }
}

pub(super) struct UserParameter<'a> {
    pub(super) record: &'a cadmpeg_f3d_native::records::parameters::DesignParameter,
    pub(super) family_discriminator:
        cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator,
    pub(super) source_ordinal: u32,
    pub(super) name: &'a str,
    pub(super) expression: &'a str,
    pub(super) evaluated: f64,
    pub(super) comment: Option<&'a str>,
}

pub(super) fn encode_document_parameters(
    parameters: &[UserParameter<'_>],
    collection_record_index: u32,
) -> Result<ParameterRecords, CodecError> {
    let mut out = DesignRecords::default();
    write_document_parameters(&mut out, parameters, collection_record_index)?;
    Ok(ParameterRecords {
        bytes: out.bytes,
        indices: parameters
            .iter()
            .map(|parameter| parameter.record.record_index)
            .collect(),
    })
}

pub(super) fn write_document_parameters(
    out: &mut DesignRecords,
    parameters: &[UserParameter<'_>],
    collection_record_index: u32,
) -> Result<(), CodecError> {
    let mut parameter_indices = std::collections::BTreeSet::new();
    let mut parameter_ordinals = std::collections::BTreeSet::new();
    for UserParameter {
        record: parameter,
        family_discriminator,
        source_ordinal,
        name,
        expression,
        evaluated,
        comment,
    } in parameters
    {
        if !parameter_indices.insert(parameter.record_index)
            || !parameter_ordinals.insert(*source_ordinal)
        {
            return Err(CodecError::InvalidInput(format!(
                "F3D Design parameter {} duplicates a record index or source ordinal",
                parameter.id
            )));
        }
        out.parameter(&ParameterShape {
            class: &parameter.class_tag,
            record: parameter.record_index,
            discriminator: family_discriminator.code(),
            comment: comment.unwrap_or_else(|| parameter.comment().unwrap_or_default()),
            ordinal: *source_ordinal,
            owner: None,
            expression,
            // The last byte is the document flag.
            trailer: &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            kind: "User Parameter",
            unit: parameter.unit().map_or("", |unit| unit.value.as_str()),
            name,
            value: *evaluated,
            collection: collection_record_index,
        })?;
    }
    Ok(())
}

fn encode_sketch_point(
    out: &mut DesignRecords,
    point: &cadmpeg_f3d_native::records::sketch_geometry::SketchPoint,
) -> Result<(), CodecError> {
    let owner_reference = point.owner_reference.ok_or_else(|| {
        CodecError::malformed(format_args!(
            "source-less sketch point {} has no direct owner",
            point.id
        ))
    })?;
    let SketchPointRecordForm::Version11 {
        padded_paired_reference,
        derived_type: false,
        entity_genesis,
        depth,
        persistent_id,
        flags,
        closure,
        ..
    } = point.record_form()
    else {
        return Err(CodecError::NotImplemented(format!(
            "source-less sketch point {} requires the version-11 member sequence",
            point.id
        )));
    };
    let coordinates = point.coordinates();
    out.sketch_point(&SketchPointShape {
        class: &point.class_tag,
        record: point.record_index,
        genesis: *entity_genesis,
        identity: persistent_id.get(),
        companion: point.paired_reference,
        companion_padding: if *padded_paired_reference { 4 } else { 0 },
        flags: flags.map(u8::from),
        at: [coordinates.u, coordinates.v, depth.get()].map(|value| value / LEN_TO_MM),
        closure: (closure.selector(), closure.state()),
        owner: owner_reference,
    })
}

fn encode_sketch_curve_identity(
    out: &mut DesignRecords,
    curve: &cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity,
    base_version: u32,
) -> Result<(), CodecError> {
    let owner_reference = curve.owner_reference.ok_or_else(|| {
        CodecError::malformed(format_args!(
            "source-less sketch curve {} has no direct owner",
            curve.id
        ))
    })?;
    out.sketch_curve_head(
        &curve.class_tag,
        curve.record_index,
        curve.entity_genesis,
        [curve.primary_id.get(), curve.secondary_id],
    )?;
    match curve.geometry.as_ref() {
        Some(SketchCurveGeometry::Nurbs {
            carrier_reference,
            subtype_class_tag,
            subtype_record_index,
            geometry,
        }) => encode_sketch_nurbs(
            out,
            *carrier_reference,
            subtype_class_tag,
            *subtype_record_index,
            geometry,
        )?,
        geometry => {
            let scalars = geometry.and_then(sketch_curve_scalars).ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "source-less sketch curve {} has no writable geometry",
                    curve.id
                ))
            })?;
            out.f64s(scalars);
        }
    }
    let slots = match curve.geometry {
        Some(SketchCurveGeometry::Line { .. }) => Some(2),
        Some(SketchCurveGeometry::Arc { .. }) => Some(3),
        _ => None,
    };
    if let Some((slots, construction)) = slots.zip(curve.construction) {
        out.zeros(slots)
            .sketch_curve_members(base_version, construction, false);
    }
    out.reference(owner_reference);
    Ok(())
}

/// The sketch NURBS null carrier reference.
///
/// `docs/formats/f3d.md`: the payload begins with "either an eight-byte
/// all-`0xff` null sentinel or a non-null u64 carrier reference".
const NULL_CARRIER_REFERENCE: u64 = u64::MAX;

fn encode_sketch_nurbs(
    out: &mut DesignRecords,
    carrier_reference: Option<u64>,
    subtype_class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
    subtype_record_index: u32,
    geometry: &cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsGeometry,
) -> Result<(), CodecError> {
    let poles = geometry.poles();
    out.u64(carrier_reference.unwrap_or(NULL_CARRIER_REFERENCE))
        .lp_ascii(subtype_class_tag.as_str())?
        .u32(subtype_record_index)
        .zeros(69)
        .byte(1)
        .byte(0)
        .u32(geometry.degree())
        .f64(geometry.fit_tolerance().get() / LEN_TO_MM);
    let coordinates = poles
        .points()
        .flat_map(|point| [point.x, point.y, point.z].map(|value| value / LEN_TO_MM));
    out.count(geometry.knots().len(), "sketch NURBS knot")?
        .count(geometry.knots().len(), "sketch NURBS knot")?
        .u32(8)
        .f64s(geometry.knots().iter().copied())
        .count(poles.weights().len(), "sketch NURBS weight")?
        .count(poles.weights().len(), "sketch NURBS weight")?
        .u32(8)
        .f64s(poles.weights())
        .count(poles.point_count(), "sketch NURBS point")?
        .count(poles.point_count(), "sketch NURBS point")?
        .u32(8)
        .f64s(coordinates);
    Ok(())
}

fn sketch_text_bytes(text: &SketchText) -> Result<&[u8], CodecError> {
    let decoded = crate::design::decode::sketch::decode_sketch_text_record(
        &text.raw_bytes,
        "Design/BulkStream.dat",
        text.class_tag.clone(),
        text.class_version,
        text.record_index,
        0,
    )
    .ok_or_else(|| {
        CodecError::malformed(format_args!("invalid raw sketch-text record {}", text.id))
    })?;
    let common_header_matches = text.raw_bytes.get(0..4) == Some(&3u32.to_le_bytes())
        && text.raw_bytes.get(4..7) == Some(text.class_tag.as_bytes());
    let legacy_index_matches =
        text.raw_bytes.get(7..15) == Some(&u64::from(text.record_index).to_le_bytes());
    let indexed_index_matches = text.raw_bytes.get(7..11) == Some(&text.record_index.to_le_bytes())
        && text.raw_bytes.get(11..20) == Some(&[0; 9]);
    let header_matches = common_header_matches && (legacy_index_matches || indexed_index_matches);
    let fields_match = decoded.owner_reference == text.owner_reference
        && decoded.entity_genesis == text.entity_genesis
        && decoded.persistent_id == text.persistent_id
        && decoded.base_id == text.base_id
        && decoded.text == text.text
        && decoded.font_family == text.font_family
        && decoded.height == text.height
        && decoded.color == text.color
        && decoded.layout == text.layout;
    if !header_matches || !fields_match {
        return Err(CodecError::malformed(format_args!(
            "sketch-text record {} fields disagree with its raw bytes",
            text.id
        )));
    }
    Ok(&text.raw_bytes)
}

const SKETCH_RELATION_RECORD_FILLED_LEN: usize = 101;

fn encode_sketch_relation(
    out: &mut DesignRecords,
    relation: &cadmpeg_f3d_native::records::sketch_relations::SketchRelation,
) -> Result<(), CodecError> {
    let members = relation
        .members()
        .iter()
        .map(|member| {
            let ordinal = member.relation_ordinal.ok_or_else(|| {
                CodecError::InvalidInput(
                    "sketch relation member relation_ordinal: the Design record states a u32 \
                     ordinal for every member, and this member retains none"
                        .into(),
                )
            })?;
            Ok((member.reference.record_index(), ordinal))
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    let references = relation
        .auxiliary_references()
        .values()
        .chain(std::iter::once(&relation.owner_reference))
        .copied()
        .collect::<Vec<_>>();
    let results = relation
        .return_members()
        .iter()
        .map(|member| member.reference.record_index())
        .collect::<Vec<_>>();
    let state = relation.definition.state();
    let last = crate::design::decode::sketch::plain_relation_final_byte(
        relation.raw_bytes(),
        state,
        results.len(),
    );
    let start = out.bytes.len();
    out.sketch_relation(&SketchRelationShape {
        class: &relation.class_tag,
        record: relation.record_index,
        members: &members,
        genesis: relation.entity_genesis,
        subclass: &[],
        references: &references,
        state,
        results: &results,
        last: last.unwrap_or(0),
    })?;
    let written =
        out.bytes.len().checked_sub(start).ok_or_else(|| {
            CodecError::malformed("sketch relation record shrunk during encoding")
        })?;
    if let Some(missing) = SKETCH_RELATION_RECORD_FILLED_LEN.checked_sub(written) {
        out.zeros(missing);
    }
    Ok(())
}

/// Append the `DesignConfigurationRoot` record `record_index` of type
/// `class_tag`, which names row `row_id` of table `table_id` (f3d.md §1.2).
pub(super) fn encode_configuration_root(
    bulk: &mut EncodedDesignBulkStream,
    class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
    record_index: u32,
    table_id: &str,
    row_id: &str,
) -> Result<(), CodecError> {
    use crate::layout::configuration_root_prefix as root;

    let mut out = DesignRecords::default();
    out.record(class_tag, record_index)
        .u32(root::ZERO_U32_VALUE)
        .lp_ascii(crate::design::decode::configuration_root::ROOT_KEY)?
        .zeros(
            root::CONSTANT_ONE
                .checked_sub(root::ZERO_RUN_11)
                .ok_or_else(|| {
                    CodecError::malformed("configuration root prefix layout underflows")
                })?,
        )
        .raw(&root::CONSTANT_ONE_VALUE.to_le_bytes())
        .lp_utf16(table_id)?
        .lp_utf16(row_id)?
        .u32(0);
    bulk.primary_records
        .push(primary_record(u64::from(record_index), bulk.bytes.len()));
    bulk.bytes.extend(out.bytes);
    Ok(())
}

fn construction_recipe_name(kind: ConstructionRecipeKind) -> &'static str {
    match kind {
        ConstructionRecipeKind::Body => "body_recipe_data",
        ConstructionRecipeKind::Face => "face_recipe_data",
        ConstructionRecipeKind::BoundedFace => "bounded_face_recipe_data",
        ConstructionRecipeKind::Edge => "edge_recipe_data",
        ConstructionRecipeKind::Vertex => "vertex_recipe_data",
    }
}

fn standalone_references(native: &F3dNative) -> Result<Vec<&PersistentReference>, CodecError> {
    let mut restated = BTreeMap::<(u8, u64), usize>::new();
    let mut restate = |kind: PersistentReferenceKind, value: u64| -> Result<(), CodecError> {
        let count = restated
            .entry((reference_kind_key(kind), value))
            .or_default();
        *count = count.checked_add(1_usize).ok_or_else(|| {
            CodecError::NotImplemented("persistent reference count overflows usize".into())
        })?;
        Ok(())
    };
    for point in &native.sketch_points {
        if let Some(persistent_id) = point.persistent_id() {
            restate(PersistentReferenceKind::Point, persistent_id)?;
        }
    }
    for curve in &native.sketch_curve_identities {
        restate(
            PersistentReferenceKind::CurvePrimary,
            curve.primary_id.get(),
        )?;
        restate(PersistentReferenceKind::CurveSecondary, curve.secondary_id)?;
    }
    let mut standalone = Vec::new();
    for reference in &native.persistent_references {
        match restated.get_mut(&(reference_kind_key(reference.kind), reference.value)) {
            Some(count) if *count > 0 => {
                *count = count.checked_sub(1_usize).ok_or_else(|| {
                    CodecError::malformed("persistent reference restatement count underflowed")
                })?;
            }
            _ => standalone.push(reference),
        }
    }
    Ok(standalone)
}

fn reference_kind_key(kind: PersistentReferenceKind) -> u8 {
    match kind {
        PersistentReferenceKind::Point => 0,
        PersistentReferenceKind::CurvePrimary => 1,
        PersistentReferenceKind::CurveSecondary => 2,
    }
}

fn persistent_reference_name(kind: PersistentReferenceKind) -> &'static [u8] {
    match kind {
        PersistentReferenceKind::Point => b"pt_tag",
        PersistentReferenceKind::CurvePrimary => b"crv_primary_id",
        PersistentReferenceKind::CurveSecondary => b"crv_secondary_id",
    }
}

/// The Design `MetaStream` of `registry`'s types and the primary index of
/// `bulk`, the sibling `BulkStream`. Each type lists only the records `bulk`
/// holds (f3d.md §3.1).
pub(super) fn encode_design_metastream(
    registry: &GeneratedDesignRegistry,
    bulk: Option<&EncodedDesignBulkStream>,
) -> Result<Option<Vec<u8>>, CodecError> {
    if registry.types.is_empty() {
        return Ok(None);
    }
    let written = bulk
        .map(EncodedDesignBulkStream::written)
        .unwrap_or_default();
    let types = registry
        .types
        .iter()
        .map(|row| row.listing(&written))
        .collect::<Vec<_>>();
    let highest = types.iter().flat_map(|row| &row.entity_ids).max();
    let next_entity = highest.map_or(Ok(1), |id| {
        id.checked_add(1).ok_or_else(|| {
            CodecError::Malformed("generated Design next entity id overflows".into())
        })
    })?;
    GeneratedMetaStream {
        header: SegmentHeader {
            name: "Design",
            id: 0,
            generation: [0; 3],
            type_name: "FusionDesignSegmentType",
            type_code: 1,
        },
        types: &types,
        named: &[],
        primary: bulk.map_or(&[], |bulk| &bulk.primary_records),
        secondary: &[],
        next_entity,
    }
    .encode()
    .map(Some)
}

fn encode_browser_nodes(
    out: &mut DesignRecords,
    registry: &GeneratedDesignRegistry,
) -> Result<(), CodecError> {
    let Some(browser_nodes) = &registry.browser_nodes else {
        return Ok(());
    };
    for node in &browser_nodes.nodes {
        out.record(&browser_nodes.class_tag, node.record_index)
            .zeros(10)
            .lp_utf16(&node.node_guid)?
            .byte(u8::from(!node.visible))
            .byte(1)
            .byte(1)
            .u64(node.entity_suffix)
            .zeros(2);
    }
    Ok(())
}

pub(super) fn native_lp_ascii(out: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    if !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(CodecError::NotImplemented(
            "Design MetaStream strings must contain printable ASCII".into(),
        ));
    }
    push_lp_text(out, value)
}

#[cfg(test)]
mod tests {
    fn registry_with_entity(entity_id: u64) -> super::GeneratedDesignRegistry {
        super::GeneratedDesignRegistry::from_types(vec![
            super::super::presentation::GeneratedDesignType {
                type_guid: "11111111-2222-3333-4444-555555555555"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                base_type_guid: None,
                version: 1,
                module: "Fusion".into(),
                entity_ids: vec![entity_id],
            },
        ])
    }

    fn written_record(entity_id: u64) -> super::EncodedDesignBulkStream {
        super::EncodedDesignBulkStream {
            primary_records: vec![crate::metastream::RecordIndexEntry {
                entity_id,
                bulk_offset: 0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn metastream_rejects_overflowed_next_entity_id() {
        let error = super::encode_design_metastream(
            &registry_with_entity(u64::MAX),
            Some(&written_record(u64::MAX)),
        )
        .expect_err("the next identity cannot be represented");
        assert!(
            matches!(error, cadmpeg_core::CodecError::Malformed(ref message)
            if message == "generated Design next entity id overflows")
        );
    }

    #[test]
    fn encode_browser_nodes_writes_full_local_reference_tail() {
        let guid = "11111111-2222-8333-A444-555555555555";
        let mut registry = registry_with_entity(100);
        registry.browser_nodes = Some(super::super::presentation::GeneratedBrowserNodes {
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "257".to_owned(),
            )
            .unwrap(),
            nodes: vec![super::super::presentation::GeneratedBrowserNode {
                body: cadmpeg_ir::ids::BodyId::mint("f3d:brep:body#1").unwrap(),
                entity_suffix: 42,
                node_guid: guid.to_owned(),
                record_index: 100,
                visible: true,
            }],
        });
        let mut out = super::DesignRecords::default();
        super::encode_browser_nodes(&mut out, &registry).expect("encode browser node");
        let out = out.bytes;
        let (_, after_guid) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(&out, 21, 36..=36)
            .expect("GUID at offset 21");
        let mut cursor = after_guid + 2;
        let (target, _) = cadmpeg_f3d_native::bytes::take_reference(&out, &mut cursor)
            .and_then(cadmpeg_f3d_native::bytes::Reference::into_local)
            .expect("browser node writes complete local reference");
        assert_eq!(target, 42);
        assert_eq!(cursor, out.len());
    }
}

#[cfg(test)]
mod relation_ordinal_tests {
    use super::{encode_sketch_relation, DesignRecords};
    use cadmpeg_f3d_native::records::{
        identity::ReferenceRun,
        references::DesignClassTag,
        sketch_relations::{
            SketchRelation, SketchRelationDefinition, SketchRelationDraft, SketchRelationMember,
            SketchRelationReturnMember,
        },
    };

    #[test]
    fn a_member_with_no_retained_ordinal_is_refused_by_name() {
        let draft = |relation_ordinal: Option<u32>| SketchRelationDraft {
            id: "f3d:native:sketch-relation#ordinal".into(),
            record_index: 10,
            class_tag: DesignClassTag::try_from("300".to_owned()).unwrap(),
            byte_offset: 0,
            state_offset: 0,
            owner_reference: 1,
            owner_entity_id: None,
            owner_reference_offset: 0,
            auxiliary_references: ReferenceRun::located(Vec::new()),
            rectangular_counted_reference_count: None,
            members: vec![SketchRelationMember {
                relation_ordinal,
                ..SketchRelationMember::from_index(1)
            }]
            .try_into()
            .unwrap(),
            definition: SketchRelationDefinition::new(1, None).unwrap(),
            entity_genesis: None,
            return_members: vec![SketchRelationReturnMember::from_index(1)]
                .try_into()
                .unwrap(),
            raw_bytes: vec![0; 160],
        };

        let mut out = DesignRecords::default();
        encode_sketch_relation(&mut out, &SketchRelation::try_new(draft(Some(0))).unwrap())
            .expect("a stated ordinal writes");

        let mut out = DesignRecords::default();
        let error =
            encode_sketch_relation(&mut out, &SketchRelation::try_new(draft(None)).unwrap())
                .expect_err("a member that retains no ordinal has no bytes to write");
        assert!(
            error.to_string().contains("relation_ordinal"),
            "the refusal names the field: {error}"
        );
    }
}
