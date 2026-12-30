// SPDX-License-Identifier: Apache-2.0
//! Built-in history-record decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use std::collections::HashSet;
use std::ops::Range;

use crate::chunks::{ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::{next_class_wrapper, parse_class_wrapper};
use crate::polyedge::{EdgeDomains, PolyEdge, Segment};
use crate::records::{OpaqueRecord, Record};
use crate::settings::{point, utf16_retained, vector, xform, Point3, Vector3, Xform};
use crate::wire::{uuid, Uuid};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;

const HISTORY_RECORD: u32 = 0x2000_807b;
const HISTORY_CLASS: Uuid = Uuid::from_canonical([
    0xec, 0xd0, 0xfd, 0x2f, 0x20, 0x88, 0x49, 0xdc, 0x96, 0x41, 0x9c, 0xf7, 0xa2, 0x8f, 0xfa, 0x6b,
]);
const VALUE_CAP: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordType {
    HistoryParameters,
    FeatureParameters,
}

impl RecordType {
    const fn name(self) -> &'static str {
        match self {
            Self::HistoryParameters => "history_parameters",
            Self::FeatureParameters => "feature_parameters",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoryValue {
    id: i32,
    pub(crate) value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    None,
    Booleans(Vec<bool>),
    Integers(Vec<i32>),
    Doubles(Vec<f64>),
    Colors(Vec<[u8; 4]>),
    Points(Vec<Point3>),
    Vectors(Vec<Vector3>),
    Transforms(Vec<Xform>),
    Strings(Vec<String>),
    ObjectReferences(Vec<ObjectReference>),
    Geometries(Vec<EmbeddedGeometry>),
    Uuids(Vec<Uuid>),
    PolyEdges(Vec<HistoryPolyEdge>),
    SubdEdgeChains(Vec<SubdEdgeChain>),
    Opaque { type_code: i32 },
}

impl Value {
    const fn type_code(&self) -> i32 {
        match self {
            Self::None => 0,
            Self::Booleans(_) => 1,
            Self::Integers(_) => 2,
            Self::Doubles(_) => 3,
            Self::Colors(_) => 4,
            Self::Points(_) => 5,
            Self::Vectors(_) => 6,
            Self::Transforms(_) => 7,
            Self::Strings(_) => 8,
            Self::ObjectReferences(_) => 9,
            Self::Geometries(_) => 10,
            Self::Uuids(_) => 11,
            Self::PolyEdges(_) => 13,
            Self::SubdEdgeChains(_) => 14,
            Self::Opaque { type_code } => *type_code,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EmbeddedGeometry {
    class_id: Uuid,
    class_data_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SubdEdgeChain {
    subd_id: Uuid,
    edges: Option<Vec<SubdEdge>>,
}

#[derive(Debug, Clone, PartialEq)]
struct SubdEdge {
    id: u32,
    reversed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoryReference {
    pub(crate) curve: crate::history::ObjectReference,
    pub(crate) sub_domain: [f64; 2],
    pub(crate) domains: Option<EdgeDomains>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoryPolyEdge {
    pub(crate) polyedge: PolyEdge<HistoryReference>,
    pub(crate) evaluation_mode: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectReference {
    object_id: Uuid,
    component: [i32; 2],
    geometry_type: i32,
    point: Point3,
    evaluation: EvaluationParameter,
    instance_path: Vec<InstanceReference>,
    osnap_mode: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
struct EvaluationParameter {
    parameter_type: i32,
    component: [i32; 2],
    parameters: [f64; 4],
    intervals: [Option<[f64; 2]>; 3],
}

#[derive(Debug, Clone, PartialEq)]
struct InstanceReference {
    reference_id: Uuid,
    transform: Xform,
    definition_id: Uuid,
    geometry_index: i32,
    evaluation: Option<InstanceEvaluation>,
}

#[derive(Debug, Clone, PartialEq)]
struct InstanceEvaluation {
    component: [i32; 2],
    parameter: EvaluationParameter,
}

struct UuidText<'a>(&'a Uuid);

impl serde::Serialize for UuidText<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self.0)
    }
}

struct UuidList<'a>(&'a [Uuid]);

impl serde::Serialize for UuidList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(UuidText))
    }
}

#[derive(serde::Serialize)]
struct NativeHistoryRecord<'a> {
    id: &'a str,
    source_offset: u64,
    source_uuid: Option<UuidText<'a>>,
    command_uuid: UuidText<'a>,
    record_version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    record_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    copy_on_replace: Option<bool>,
    antecedent_object_uuids: UuidList<'a>,
    descendant_object_uuids: UuidList<'a>,
    value_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoryRecord {
    pub(crate) source_range: Range<usize>,
    id: Uuid,
    version: i32,
    command_id: Uuid,
    descendants: Vec<Uuid>,
    antecedents: Vec<Uuid>,
    pub(crate) values: Vec<HistoryValue>,
    record_type: Option<RecordType>,
    copy_on_replace: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HistoryScan {
    pub(crate) records: Vec<HistoryRecord>,
    pub(crate) opaque_records: Vec<OpaqueRecord>,
}

fn anonymous(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(BoundedReader<'_>, usize, u32), FramingError> {
    let (chunk, reader, (major, minor)) = crate::chunks::open_versioned_anonymous(
        bytes,
        offset,
        end,
        archive,
        "expected long anonymous chunk",
    )?;
    if major != 1 || minor < 0 {
        return Err(FramingError::unsupported(
            chunk.body().start,
            "unsupported anonymous major version",
        ));
    }
    Ok((reader, chunk.next_offset(), minor.cast_unsigned()))
}

fn count(reader: &mut BoundedReader<'_>, element_size: usize) -> Result<usize, FramingError> {
    reader.checked_count(element_size, VALUE_CAP)
}

fn uuid_list(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(Vec<Uuid>, usize), FramingError> {
    let mut reader = BoundedReader::new(bytes, offset, end)?;
    let (chunk, mut payload, count) =
        crate::wire::open_uuid_list(&mut reader, archive, "UUID list", VALUE_CAP)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(uuid(&mut payload)?);
    }
    payload.skip_remaining()?;
    Ok((values, chunk.next_offset()))
}

fn array<'a, T>(
    reader: &mut BoundedReader<'a>,
    element_size: usize,
    mut read: impl FnMut(&mut BoundedReader<'a>) -> Result<T, FramingError>,
) -> Result<Vec<T>, FramingError> {
    let count = count(reader, element_size)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(read(reader)?);
    }
    Ok(values)
}

fn skip_to(reader: &mut BoundedReader<'_>, target: usize) -> Result<(), FramingError> {
    let position = reader.position();
    let delta = target
        .checked_sub(position)
        .ok_or(FramingError::Overflow { offset: position })?;
    reader.skip(delta)
}

fn chunk_list<'a, T>(
    parent: &mut BoundedReader<'_>,
    mut list: BoundedReader<'a>,
    next: usize,
    read: impl FnMut(&mut BoundedReader<'a>) -> Result<T, FramingError>,
) -> Result<Vec<T>, FramingError> {
    let values = array(&mut list, 1, read)?;
    list.skip_remaining()?;
    skip_to(parent, next)?;
    Ok(values)
}

fn component(reader: &mut BoundedReader<'_>) -> Result<[i32; 2], FramingError> {
    Ok([reader.i32()?, reader.i32()?])
}

fn interval(reader: &mut BoundedReader<'_>) -> Result<[f64; 2], FramingError> {
    Ok([reader.f64()?, reader.f64()?])
}

fn evaluation(
    reader: &mut BoundedReader<'_>,
    interval_count: usize,
) -> Result<EvaluationParameter, FramingError> {
    let parameter_type = reader.i32()?;
    let component = component(reader)?;
    let parameters = [reader.f64()?, reader.f64()?, reader.f64()?, reader.f64()?];
    let mut intervals = [None; 3];
    for value in intervals.iter_mut().take(interval_count) {
        *value = Some(interval(reader)?);
    }
    Ok(EvaluationParameter {
        parameter_type,
        component,
        parameters,
        intervals,
    })
}

fn instance_reference(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(InstanceReference, usize), FramingError> {
    let (mut reader, next, minor) = anonymous(bytes, offset, end, archive)?;
    let reference_id = uuid(&mut reader)?;
    let transform = xform(&mut reader)?;
    let definition_id = uuid(&mut reader)?;
    let geometry_index = reader.i32()?;
    let evaluation = if minor >= 1 {
        let component = component(&mut reader)?;
        let (mut nested, nested_next, _) =
            anonymous(bytes, reader.position(), reader.end(), archive)?;
        let evaluation = evaluation(&mut nested, 3)?;
        nested.skip_remaining()?;
        skip_to(&mut reader, nested_next)?;
        Some(InstanceEvaluation {
            component,
            parameter: evaluation,
        })
    } else {
        None
    };
    reader.skip_remaining()?;
    Ok((
        InstanceReference {
            reference_id,
            transform,
            definition_id,
            geometry_index,
            evaluation,
        },
        next,
    ))
}

fn object_reference(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(ObjectReference, usize), FramingError> {
    let (mut reader, next, minor) = anonymous(bytes, offset, end, archive)?;
    let object_id = uuid(&mut reader)?;
    let component = component(&mut reader)?;
    let geometry_type = reader.i32()?;
    let point = point(&mut reader)?;
    let mut evaluation = evaluation(&mut reader, 0)?;
    let path_count = count(&mut reader, 1)?;
    let mut instance_path = Vec::new();
    for _ in 0..path_count {
        let (value, value_next) =
            instance_reference(bytes, reader.position(), reader.end(), archive)?;
        skip_to(&mut reader, value_next)?;
        instance_path.push(value);
    }
    if minor >= 1 {
        evaluation.intervals[0] = Some(interval(&mut reader)?);
        evaluation.intervals[1] = Some(interval(&mut reader)?);
    }
    if minor >= 2 {
        evaluation.intervals[2] = Some(interval(&mut reader)?);
    }
    let osnap_mode = (minor >= 3).then(|| reader.i32()).transpose()?;
    reader.skip_remaining()?;
    Ok((
        ObjectReference {
            object_id,
            component,
            geometry_type,
            point,
            evaluation,
            instance_path,
            osnap_mode,
        },
        next,
    ))
}

fn object_references(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<ObjectReference>, FramingError> {
    let count = count(reader, 1)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, next) = object_reference(
            reader.backing_bytes(),
            reader.position(),
            reader.end(),
            archive,
        )?;
        skip_to(reader, next)?;
        values.push(value);
    }
    Ok(values)
}

fn anonymous_chunk_list<T>(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    min_minor: u32,
    version_error: &str,
    read_item: impl FnMut(&mut BoundedReader<'_>) -> Result<T, FramingError>,
) -> Result<Vec<T>, FramingError> {
    let (list, next, minor) = anonymous(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
    )?;
    if minor < min_minor {
        return Err(FramingError::unsupported(list.position(), version_error));
    }
    chunk_list(reader, list, next, read_item)
}

fn geometries(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<EmbeddedGeometry>, FramingError> {
    anonymous_chunk_list(reader, archive, 0, "", |nested| {
        let class = next_class_wrapper(nested.backing_bytes(), nested, archive, warnings)?;
        Ok(EmbeddedGeometry {
            class_id: class.class_uuid,
            class_data_range: class.class_data_range,
        })
    })
}

fn curve_proxy(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(Segment<HistoryReference>, usize), FramingError> {
    let (mut reader, next, minor) = anonymous(bytes, offset, end, archive)?;
    let (curve, curve_next) = object_reference(bytes, reader.position(), reader.end(), archive)?;
    skip_to(&mut reader, curve_next)?;
    let reversed = reader.bool()?;
    let full_domain = interval(&mut reader)?;
    let sub_domain = interval(&mut reader)?;
    let proxy_domain = interval(&mut reader)?;
    let domains = if minor >= 1 {
        Some(EdgeDomains {
            edge: interval(&mut reader)?,
            trim: interval(&mut reader)?,
        })
    } else {
        None
    };
    reader.skip_remaining()?;
    Ok((
        Segment {
            reference: HistoryReference {
                curve,
                sub_domain,
                domains,
            },
            reversed,
            domain: full_domain,
            proxy_domain,
        },
        next,
    ))
}

fn poly_edge(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(HistoryPolyEdge, usize), FramingError> {
    let (mut reader, next, _) = anonymous(bytes, offset, end, archive)?;
    let segment_count = count(&mut reader, 1)?;
    let mut segments = Vec::new();
    for _ in 0..segment_count {
        let (segment, segment_next) = curve_proxy(bytes, reader.position(), reader.end(), archive)?;
        skip_to(&mut reader, segment_next)?;
        segments.push(segment);
    }
    let parameters_offset = reader.position();
    let parameters = array(&mut reader, 8, BoundedReader::f64)?;
    let expected_parameters = if segment_count == 0 {
        0
    } else {
        segment_count.checked_add(1).ok_or(FramingError::Overflow {
            offset: parameters_offset,
        })?
    };
    if parameters.len() != expected_parameters {
        return Err(FramingError::structural(
            parameters_offset,
            "polyedge parameter count mismatch",
        ));
    }
    let evaluation_mode = reader.i32()?;
    reader.skip_remaining()?;
    Ok((
        HistoryPolyEdge {
            polyedge: PolyEdge {
                parameters,
                segments,
            },
            evaluation_mode,
        },
        next,
    ))
}

fn poly_edges(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<HistoryPolyEdge>, FramingError> {
    anonymous_chunk_list(reader, archive, 0, "", |nested| {
        let (value, value_next) = poly_edge(
            nested.backing_bytes(),
            nested.position(),
            nested.end(),
            archive,
        )?;
        skip_to(nested, value_next)?;
        Ok(value)
    })
}

fn subd_edge_chain(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(SubdEdgeChain, usize), FramingError> {
    let (mut reader, next, minor) = anonymous(bytes, offset, end, archive)?;
    if minor < 1 {
        return Err(FramingError::unsupported(
            reader.position(),
            "unsupported SubD edge-chain version",
        ));
    }
    let subd_id = uuid(&mut reader)?;
    let count = count(&mut reader, 1)?;
    let edge_ids = array(&mut reader, 4, BoundedReader::u32)?;
    let orientations = array(&mut reader, 1, BoundedReader::u8)?;
    let position = reader.position();
    let orientation_start = position
        .checked_sub(orientations.len())
        .ok_or(FramingError::Overflow { offset: position })?;
    for (index, orientation) in orientations.iter().enumerate() {
        if *orientation > 1 {
            let offset = orientation_start
                .checked_add(index)
                .ok_or(FramingError::Overflow {
                    offset: orientation_start,
                })?;
            return Err(FramingError::structural(
                offset,
                "invalid history SubD edge orientation",
            ));
        }
    }
    let edges = if edge_ids.len() != count || orientations.len() != count {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!("redundant history SubD edge-chain count mismatch; both arrays dropped"),
        );
        None
    } else {
        Some(
            edge_ids
                .into_iter()
                .zip(orientations)
                .map(|(id, orientation)| SubdEdge {
                    id,
                    reversed: orientation == 1,
                })
                .collect(),
        )
    };
    reader.skip_remaining()?;
    Ok((SubdEdgeChain { subd_id, edges }, next))
}

fn subd_edge_chains(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<SubdEdgeChain>, FramingError> {
    anonymous_chunk_list(
        reader,
        archive,
        1,
        "unsupported SubD edge-chain list version",
        |nested| {
            let (value, value_next) = subd_edge_chain(
                nested.backing_bytes(),
                nested.position(),
                nested.end(),
                archive,
                warnings,
            )?;
            skip_to(nested, value_next)?;
            Ok(value)
        },
    )
}

#[cfg(test)]
fn parse_value(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(HistoryValue, usize), FramingError> {
    let mut warnings = Diagnostics::new();
    parse_value_with_warnings(ctx, bytes, offset, end, archive, &mut warnings)
}

fn parse_value_with_warnings(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(HistoryValue, usize), FramingError> {
    let (mut reader, next, _) = anonymous(bytes, offset, end, archive)?;
    let type_code = reader.i32()?;
    let id = reader.i32()?;
    let value = match type_code {
        0 => Value::None,
        1 => Value::Booleans(array(&mut reader, 1, BoundedReader::bool)?),
        2 => Value::Integers(array(&mut reader, 4, BoundedReader::i32)?),
        3 => Value::Doubles(array(&mut reader, 8, BoundedReader::f64)?),
        4 => Value::Colors(array(&mut reader, 4, BoundedReader::array)?),
        5 => Value::Points(array(&mut reader, 24, point)?),
        6 => Value::Vectors(array(&mut reader, 24, vector)?),
        7 => Value::Transforms(array(&mut reader, 128, xform)?),
        8 => Value::Strings(array(&mut reader, 4, |reader| {
            utf16_retained(ctx, reader, "Rhino history string")
        })?),
        9 => Value::ObjectReferences(object_references(&mut reader, archive)?),
        10 => Value::Geometries(geometries(&mut reader, archive, warnings)?),
        11 => Value::Uuids(array(&mut reader, 16, uuid)?),
        13 => Value::PolyEdges(poly_edges(&mut reader, archive)?),
        14 => Value::SubdEdgeChains(subd_edge_chains(&mut reader, archive, warnings)?),
        _ => {
            reader.skip(reader.remaining())?;
            Value::Opaque { type_code }
        }
    };
    reader.skip_remaining()?;
    Ok((HistoryValue { id, value }, next))
}

fn parse_record(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<HistoryRecord, FramingError> {
    if record.typecode != HISTORY_RECORD || record.is_short() {
        return Err(FramingError::structural(
            record.range.start,
            "invalid history table record",
        ));
    }
    let class = parse_class_wrapper(bytes, record.body(), archive, warnings)?;
    if class.class_uuid != HISTORY_CLASS {
        return Err(FramingError::structural(
            record.body().start,
            format!("history record has class {}", class.class_uuid),
        ));
    }
    let (mut reader, _next, minor) = anonymous(
        bytes,
        class.class_data_range.start,
        class.class_data_range.end,
        archive,
    )?;
    let id = uuid(&mut reader)?;
    let version = reader.i32()?;
    let command_id = uuid(&mut reader)?;
    let (descendants, next) = uuid_list(bytes, reader.position(), reader.end(), archive)?;
    skip_to(&mut reader, next)?;
    let (antecedents, next) = uuid_list(bytes, reader.position(), reader.end(), archive)?;
    skip_to(&mut reader, next)?;
    let values = anonymous_chunk_list(&mut reader, archive, 0, "", |nested| {
        let (value, value_next) = parse_value_with_warnings(
            ctx,
            bytes,
            nested.position(),
            nested.end(),
            archive,
            warnings,
        )?;
        skip_to(nested, value_next)?;
        Ok(value)
    })?;
    let record_type = if minor >= 1 {
        let offset = reader.position();
        match reader.i32()? {
            0 => Some(RecordType::HistoryParameters),
            1 => Some(RecordType::FeatureParameters),
            _ => {
                return Err(FramingError::structural(
                    offset,
                    "invalid history record type",
                ))
            }
        }
    } else {
        None
    };
    let copy_on_replace = (minor >= 2).then(|| reader.bool()).transpose()?;
    reader.skip_remaining()?;
    Ok(HistoryRecord {
        source_range: record.range.clone(),
        id,
        version,
        command_id,
        descendants,
        antecedents,
        values,
        record_type,
        copy_on_replace,
    })
}

pub(crate) fn parse_records(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &[Record],
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
    table_typecode: u32,
) -> Result<HistoryScan, FramingError> {
    let mut result = HistoryScan::default();
    for record in records {
        let parsed = parse_record(ctx, bytes, record, archive, warnings);
        let label = format!("history record at {} degraded", record.range.start);
        match warnings.optional(
            parsed,
            crate::loss::RhinoLossCode::ContainerScanDiagnostic,
            label,
        )? {
            Some(value) => result.records.push(value),
            None => result.opaque_records.push(OpaqueRecord {
                table_typecode,
                record: record.clone(),
            }),
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub(crate) enum ProjectionError {
    Admission(String),
    Codec(CodecError),
}

fn record_keys(records: &[HistoryRecord]) -> Result<(Vec<String>, usize), CodecError> {
    let mut seen = HashSet::new();
    let mut duplicates = 0_usize;
    let mut keys = Vec::new();
    for record in records {
        if !record.id.is_nil() && seen.contains(&record.id) {
            duplicates = duplicates
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("history duplicate record count overflow"))?;
        }
        let place = format_args!("offset-{}", record.source_range.start);
        keys.push(crate::wire::record_key(&mut seen, record.id, place));
    }
    Ok((keys, duplicates))
}

fn feature_id_text(key: &str) -> String {
    format!("rhino:history:feature#{key}")
}

fn native_record_id(key: &str) -> String {
    format!("rhino:history:record#{key}")
}

pub(crate) struct HistoryProjection {
    pub(crate) dropped_dependencies: usize,
    pub(crate) duplicate_ids: usize,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    records: &[HistoryRecord],
    ir: &mut cadmpeg_ir::document::CadIr,
) -> Result<HistoryProjection, ProjectionError> {
    let (keys, duplicate_ids) = record_keys(records).map_err(ProjectionError::Codec)?;
    let native_ids: Vec<String> = keys.into_iter().map(|key| native_record_id(&key)).collect();
    let producers = v11::producers(records);
    let dropped_dependencies = records
        .iter()
        .flat_map(|record| v11::distinct(&record.antecedents))
        .filter(|antecedent| matches!(producers.get(antecedent), Some(None)))
        .count();
    let native = records
        .iter()
        .enumerate()
        .map(|(index, record)| NativeHistoryRecord {
            id: &native_ids[index],
            source_offset: cadmpeg_core::decode::u64_from_index(record.source_range.start),
            source_uuid: (!record.id.is_nil()).then_some(UuidText(&record.id)),
            command_uuid: UuidText(&record.command_id),
            record_version: record.version,
            record_type: record.record_type.map(RecordType::name),
            copy_on_replace: record.copy_on_replace,
            antecedent_object_uuids: UuidList(&record.antecedents),
            descendant_object_uuids: UuidList(&record.descendants),
            value_count: record.values.len(),
        });
    ir.native
        .own_mut(token)
        .set_arena_from(ctx, "history_records", native)
        .map_err(|error| {
            let detail = error.to_string();
            match CodecError::from(error) {
                resource @ CodecError::ResourceLimit(_) => ProjectionError::Codec(resource),
                _ => ProjectionError::Admission(detail),
            }
        })?;
    Ok(HistoryProjection {
        dropped_dependencies,
        duplicate_ids,
    })
}

pub(crate) mod v11;

#[cfg(test)]
pub(crate) mod tests;
