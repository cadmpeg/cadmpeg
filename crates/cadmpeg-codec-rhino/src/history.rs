// SPDX-License-Identifier: Apache-2.0
//! Built-in history-record decoding.

use crate::loss::Diagnostics;
use std::collections::HashSet;
use std::ops::Range;

use crate::chunks::{checked_count_bytes, chunk_at, ArchiveVersion, BoundedReader, FramingError};
use crate::container::{OpaqueRecord, Record};
use crate::objects::parse_class_wrapper;
use crate::polyedge::{EdgeDomains, HistoryPolyEdge, HistoryReference, PolyEdge, Segment};
use crate::settings::{point, utf16_retained, vector, xform, Point3, Vector3, Xform};
use crate::wire::{uuid, Uuid};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

const HISTORY_RECORD: u32 = 0x2000_807b;
const ANONYMOUS: u32 = 0x4000_8000;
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
    /// The stored type code.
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
    /// `None` where the redundant counts of the chain disagree.
    edges: Option<Vec<SubdEdge>>,
}

#[derive(Debug, Clone, PartialEq)]
struct SubdEdge {
    id: u32,
    reversed: bool,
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
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for id in self.0 {
            sequence.serialize_element(&UuidText(id))?;
        }
        sequence.end()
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

/// Result of scanning the history-record table.
#[derive(Debug, Clone, Default)]
pub(crate) struct HistoryScan {
    /// Valid history records in source order.
    pub(crate) records: Vec<HistoryRecord>,
    /// Complete records whose registered class payload was not admitted.
    pub(crate) opaque_records: Vec<OpaqueRecord>,
}

fn anonymous(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(BoundedReader<'_>, usize, u32), FramingError> {
    let chunk = chunk_at(bytes, offset, end, archive, false)?;
    if chunk.typecode != ANONYMOUS || chunk.short() {
        return Err(FramingError::structural(
            offset,
            "expected long anonymous chunk",
        ));
    }
    let mut reader = BoundedReader::new(bytes, chunk.body().start, chunk.body().end)?;
    let major = reader.i32()?;
    let minor = reader.u32()?;
    if major != 1 || minor > i32::MAX.unsigned_abs() {
        return Err(FramingError::unsupported(
            chunk.body().start,
            "unsupported anonymous major version",
        ));
    }
    Ok((reader, chunk.next_offset(), minor))
}

fn count(reader: &mut BoundedReader<'_>, element_size: usize) -> Result<usize, FramingError> {
    let offset = reader.position();
    let value = reader.i32()?;
    checked_count_bytes(value, element_size, reader.remaining(), VALUE_CAP, offset)?;
    usize::try_from(value).map_err(|_| FramingError::Overflow { offset })
}

fn uuid_list(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(Vec<Uuid>, usize), FramingError> {
    let (mut reader, next, _) = anonymous(bytes, offset, end, archive)?;
    let count = count(&mut reader, 16)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(uuid(&mut reader)?);
    }
    reader.skip_remaining()?;
    Ok((values, next))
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
        reader.skip(nested_next - reader.position())?;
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
        reader.skip(value_next - reader.position())?;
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
        reader.skip(next - reader.position())?;
        values.push(value);
    }
    Ok(values)
}

fn geometries(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<EmbeddedGeometry>, FramingError> {
    let (mut nested, next, _) = anonymous(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
    )?;
    let count = count(&mut nested, 1)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let start = nested.position();
        let wrapper = chunk_at(nested.backing_bytes(), start, nested.end(), archive, false)?;
        let class = parse_class_wrapper(
            nested.backing_bytes(),
            start..wrapper.next_offset(),
            archive,
            &mut Diagnostics::new(),
        )?;
        nested.skip(wrapper.next_offset() - start)?;
        values.push(EmbeddedGeometry {
            class_id: class.class_uuid,
            class_data_range: class.class_data_range,
        });
    }
    nested.skip_remaining()?;
    reader.skip(next - reader.position())?;
    Ok(values)
}

fn curve_proxy(
    bytes: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(Segment<HistoryReference>, usize), FramingError> {
    let (mut reader, next, minor) = anonymous(bytes, offset, end, archive)?;
    let (curve, curve_next) = object_reference(bytes, reader.position(), reader.end(), archive)?;
    reader.skip(curve_next - reader.position())?;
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
        reader.skip(segment_next - reader.position())?;
        segments.push(segment);
    }
    let parameters = array(&mut reader, 8, BoundedReader::f64)?;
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
    let (mut nested, next, _) = anonymous(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
    )?;
    let count = count(&mut nested, 1)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, value_next) = poly_edge(
            nested.backing_bytes(),
            nested.position(),
            nested.end(),
            archive,
        )?;
        nested.skip(value_next - nested.position())?;
        values.push(value);
    }
    nested.skip_remaining()?;
    reader.skip(next - reader.position())?;
    Ok(values)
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
    let orientation_start = reader.position() - orientations.len();
    for (index, orientation) in orientations.iter().enumerate() {
        if *orientation > 1 {
            return Err(FramingError::structural(
                orientation_start + index,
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
    let (mut nested, next, minor) = anonymous(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
    )?;
    if minor < 1 {
        return Err(FramingError::unsupported(
            nested.position(),
            "unsupported SubD edge-chain list version",
        ));
    }
    let count = count(&mut nested, 1)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, value_next) = subd_edge_chain(
            nested.backing_bytes(),
            nested.position(),
            nested.end(),
            archive,
            warnings,
        )?;
        nested.skip(value_next - nested.position())?;
        values.push(value);
    }
    nested.skip_remaining()?;
    reader.skip(next - reader.position())?;
    Ok(values)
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
        10 => Value::Geometries(geometries(&mut reader, archive)?),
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
    reader.skip(next - reader.position())?;
    let (antecedents, next) = uuid_list(bytes, reader.position(), reader.end(), archive)?;
    reader.skip(next - reader.position())?;
    let (mut values_reader, next, _) = anonymous(bytes, reader.position(), reader.end(), archive)?;
    let value_count = count(&mut values_reader, 1)?;
    let mut values = Vec::new();
    for _ in 0..value_count {
        let (value, value_next) = parse_value_with_warnings(
            ctx,
            bytes,
            values_reader.position(),
            values_reader.end(),
            archive,
            warnings,
        )?;
        values_reader.skip(value_next - values_reader.position())?;
        values.push(value);
    }
    values_reader.skip_remaining()?;
    reader.skip(next - reader.position())?;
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

/// Decodes valid built-in records and isolates malformed records at table boundaries.
pub(crate) fn parse_records(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &[Record],
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
    table_typecode: u32,
) -> Result<HistoryScan, CodecError> {
    let mut result = HistoryScan::default();
    for record in records {
        match parse_record(ctx, bytes, record, archive, warnings) {
            Ok(value) => {
                result.records.push(value);
            }
            Err(FramingError::Resource(limit)) => return Err(CodecError::ResourceLimit(limit)),
            Err(error) => {
                warnings.push(format_args!(
                    "history record at {} degraded: {error}",
                    record.range.start
                ));

                result.opaque_records.push(OpaqueRecord {
                    table_typecode,
                    record: record.clone(),
                });
            }
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub(crate) enum ProjectionError {
    Admission(String),
    Codec(CodecError),
}

/// The identity key of each record: its UUID where no earlier record holds
/// it and it is not nil, else its source offset.
fn record_keys(records: &[HistoryRecord]) -> Vec<String> {
    let mut seen = HashSet::new();
    records
        .iter()
        .map(|record| {
            if !record.id.is_nil() && seen.insert(record.id) {
                format!("{}", record.id)
            } else {
                format!("offset-{}", record.source_range.start)
            }
        })
        .collect()
}

fn feature_id_text(key: &str) -> String {
    format!("rhino:history:feature#{key}")
}

fn native_record_id(key: &str) -> String {
    format!("rhino:history:record#{key}")
}

/// Fills the native `history_records` arena. Design features are stated by
/// [`v11::project`].
///
/// Returns the count of antecedents whose producer is a later record or is
/// ambiguous.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    records: &[HistoryRecord],
    ir: &mut cadmpeg_ir::document::CadIr,
) -> Result<usize, ProjectionError> {
    let native_ids: Vec<String> = record_keys(records)
        .into_iter()
        .map(|key| native_record_id(&key))
        .collect();
    let producers = v11::producers(records);
    let dropped_dependencies = records
        .iter()
        .enumerate()
        .flat_map(|(index, record)| {
            record
                .antecedents
                .iter()
                .map(move |antecedent| (index, antecedent))
        })
        .filter(|(index, antecedent)| match producers.get(antecedent) {
            Some(Some(producer)) => producer >= index,
            Some(None) => true,
            None => false,
        })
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
        .namespace_mut(cadmpeg_ir::codec_id!("rhino"))
        .set_arena_from(ctx, "history_records", native)
        .map_err(|error| {
            let detail = error.to_string();
            match CodecError::from(error) {
                resource @ CodecError::ResourceLimit(_) => ProjectionError::Codec(resource),
                _ => ProjectionError::Admission(detail),
            }
        })?;
    Ok(dropped_dependencies)
}

pub(crate) mod v11;

#[cfg(test)]
pub(crate) mod tests;
