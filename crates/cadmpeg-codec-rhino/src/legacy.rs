// SPDX-License-Identifier: Apache-2.0
//! Rhino V1 flat geometry and direct-record decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod annotations;
mod document;
mod preclass;

use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;

use std::collections::BTreeMap;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::{
    nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes},
    Curve, CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{IdentityKey, UnknownId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveReal};
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{Point, Vertex};
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::SourceObjectAssociation;
use serde::Serialize;

use crate::brep::{
    LegacyEdgeCurve, RawBrep, RawBrepCarrier, RawBrepFace, RawBrepLoop, RawBrepTrim, RawLoopKind,
    RawTrimIso, RawTrimKind, ValidatedRawBrep,
};
use crate::chunks::{
    chunk_at, parse_header, require_long, ArchiveVersion, BoundedReader, FramingError,
};
use crate::container::{framing_error, give_up_part, V1_RECORD_PART};
use crate::curves::DecodedGeometry;
use crate::decode::unplaced::{object_body_ids, push_wire_body, Wire};
use crate::decode::{push_point_body, ObjectDisplay};
use crate::decoded_curve::{DecodedCurve, LeafSource};
use crate::layout::file_header;
use crate::loss::{Diagnostics, RhinoLossCode};
use crate::nurbs_join::NurbsJoin;
use crate::retention::SourceRetention;
use crate::settings::{Interval, MillimeterScale};
use crate::surfaces::{DecodedSurface, TypedSurface};

const TCODE_COMMENT: u32 = 0x0000_0001;
const TCODE_RH_POINT: u32 = 0x0010_0001;
const TCODE_LEGACY_CRV: u32 = 0x0001_0008;
const TCODE_LEGACY_CRVSTUFF: u32 = 0x0001_0108;
const TCODE_LEGACY_SPL: u32 = 0x0001_0009;
const TCODE_LEGACY_SPLSTUFF: u32 = 0x0001_0109;
const TCODE_LEGACY_SHL: u32 = 0x0001_0003;
const TCODE_LEGACY_FAC: u32 = 0x0001_0004;
const TCODE_LEGACY_BND: u32 = 0x0001_0005;
const TCODE_LEGACY_TRM: u32 = 0x0001_0006;
const TCODE_LEGACY_SRF: u32 = 0x0001_0007;
const TCODE_LEGACY_SHLSTUFF: u32 = 0x0001_0103;
const TCODE_LEGACY_FACSTUFF: u32 = 0x0001_0104;
const TCODE_LEGACY_BNDSTUFF: u32 = 0x0001_0105;
const TCODE_LEGACY_TRMSTUFF: u32 = 0x0001_0106;
const TCODE_LEGACY_SRFSTUFF: u32 = 0x0001_0107;
const TCODE_MESH_OBJECT: u32 = 0x0010_0015;
const TCODE_COMPRESSED_MESH_GEOMETRY: u32 = 0x0010_0017;
const TCODE_UNIT_AND_TOLERANCES: u32 = 0x0200_0010;
const TCODE_ENDOFTABLE: u32 = 0xffff_ffff;
const TCODE_ENDOFFILE: u32 = 0x8000_7fff;
const TCODE_TEXT_BLOCK: u32 = 0x0020_0004;
const TCODE_LINEAR_DIMENSION: u32 = 0x0020_0006;
const TCODE_ANGULAR_DIMENSION: u32 = 0x0020_0007;
const TCODE_RADIAL_DIMENSION: u32 = 0x0020_0008;
const TCODE_ANNOTATION_LEADER: u32 = 0x0020_0005;
const SHARED_CRC16_LEN: usize = 2;
const TCODE_RHINOIO_OBJECT_NURBS_CURVE: u32 = 0x0002_0008;
const TCODE_RHINOIO_OBJECT_NURBS_SURFACE: u32 = 0x0002_0009;
const TCODE_RHINOIO_OBJECT_BREP: u32 = 0x0002_000b;
const TCODE_RHINOIO_OBJECT_DATA: u32 = 0x0002_fffe;

fn legacy_identity_key(value: impl Into<String>) -> Result<IdentityKey, CodecError> {
    IdentityKey::try_new(value.into())
        .map_err(|error| CodecError::malformed(format_args!("invalid V1 identity key: {error}")))
}

#[derive(Debug, Serialize)]
struct V1String {
    text: String,
    bytes: NativeBytes<Vec<u8>>,
}

#[derive(Debug, Serialize)]
struct V1Plane {
    origin: [FiniteReal; 3],
    x_axis: [FiniteReal; 3],
    y_axis: [FiniteReal; 3],
}

#[derive(Debug, Serialize)]
struct V1TextBlock {
    version: i32,
    type_flag: i32,
    plane: V1Plane,
    user_text: V1String,
    flags: i32,
    by_object: i32,
    face_name: V1String,
    face_weight: i32,
    height: FiniteReal,
    version_one_extra: Option<[FiniteReal; 2]>,
}

#[derive(Debug, Serialize)]
struct V1Leader {
    version: i32,
    type_flag: i32,
    plane: V1Plane,
    flags: i32,
    by_object: i32,
    points: Vec<[FiniteReal; 3]>,
}

#[derive(Debug, Serialize)]
struct V1LinearDimension {
    version: i32,
    annotation_type: i32,
    plane: V1Plane,
    points: Vec<[FiniteReal; 3]>,
    user_text: V1String,
    default_text: V1String,
    user_positioned_text: i32,
    flags: i32,
    by_object: i32,
}

#[derive(Debug, Serialize)]
struct V1AngularDimension {
    version: i32,
    annotation_type: i32,
    plane: V1Plane,
    angle: FiniteReal,
    radius: FiniteReal,
    extension_distances: [FiniteReal; 4],
    points: Vec<[FiniteReal; 3]>,
    user_text: V1String,
    default_text: V1String,
    user_positioned_text: i32,
    flags: i32,
    by_object: i32,
}

#[derive(Debug, Serialize)]
struct V1RadialDimension {
    version: i32,
    annotation_type: i32,
    plane: V1Plane,
    points: Vec<[FiniteReal; 3]>,
    user_text: V1String,
    default_text: V1String,
    user_positioned_text: i32,
    flags: i32,
    by_object: i32,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "fields")]
enum V1AnnotationPayload {
    TextBlock(V1TextBlock),
    Leader(V1Leader),
    LinearDimension(V1LinearDimension),
    AngularDimension(V1AngularDimension),
    RadialDimension(V1RadialDimension),
}

#[derive(Debug, Serialize)]
struct V1NurbsCurve {
    wire_version: i32,
    version: i32,
    dimension: i32,
    rational: bool,
    order: i32,
    knots: Vec<FiniteReal>,
    control_values: Vec<Vec<FiniteReal>>,
}

#[derive(Debug, Serialize)]
struct V1NurbsSurface {
    wire_version: i32,
    version: i32,
    dimension: i32,
    rational: bool,
    orders: [i32; 2],
    control_counts: [i32; 2],
    u_knots: Vec<FiniteReal>,
    v_knots: Vec<FiniteReal>,
    control_values: Vec<Vec<FiniteReal>>,
}

#[derive(Debug, Serialize)]
struct V1NurbsCurveGroup {
    segments: Vec<V1NurbsCurve>,
}

#[derive(Debug, Serialize)]
struct V1BrepVertex {
    index: i32,
    point: [FiniteReal; 3],
    edge_indices: Vec<i32>,
    tolerance: FiniteReal,
}

#[derive(Clone, Debug, Serialize)]
struct V1BrepEdge {
    index: i32,
    curve_3d_index: i32,
    domain: [FiniteReal; 2],
    vertex_indices: [i32; 2],
    trim_indices: Vec<i32>,
    tolerance: FiniteReal,
}

#[derive(Clone, Debug, Serialize)]
struct V1BrepTrim {
    index: i32,
    curve_2d_index: i32,
    domain: [FiniteReal; 2],
    edge_index: i32,
    vertex_indices: [i32; 2],
    reversed_3d: bool,
    trim_type: i32,
    iso: i32,
    loop_index: i32,
    tolerances: [FiniteReal; 2],
    old_points: [[FiniteReal; 3]; 2],
    tolerance_2d: FiniteReal,
    tolerance_3d: FiniteReal,
}

#[derive(Debug, Serialize)]
struct V1BrepLoop {
    index: i32,
    trim_indices: Vec<i32>,
    loop_type: i32,
    face_index: i32,
}

#[derive(Debug, Serialize)]
struct V1BrepFace {
    index: i32,
    loop_indices: Vec<i32>,
    surface_index: i32,
    reversed: bool,
}

#[derive(Debug, Serialize)]
struct V1NurbsBrep {
    #[serde(flatten, serialize_with = "serialize_brep_version_field")]
    wire_version: i32,
    curves_2d: Vec<V1NurbsCurveGroup>,
    curves_3d: Vec<V1NurbsCurveGroup>,
    surfaces: Vec<V1NurbsSurface>,
    vertices: Vec<V1BrepVertex>,
    edges: Vec<V1BrepEdge>,
    trims: Vec<V1BrepTrim>,
    loops: Vec<V1BrepLoop>,
    faces: Vec<V1BrepFace>,
    bbox: [[FiniteReal; 3]; 2],
}

fn serialize_brep_version_field<S: serde::Serializer>(
    version: impl std::borrow::Borrow<i32>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize_brep_version(*version.borrow(), serializer)
}

fn serialize_brep_version<S: serde::Serializer>(
    version: i32,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;

    let mut map = serializer.serialize_map(Some(2))?;
    map.serialize_entry("wire_version", &version)?;
    map.serialize_entry("version", &version)?;
    map.end()
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "fields")]
enum V1DirectPayload {
    Annotation(V1AnnotationPayload),
    NurbsCurve(V1NurbsCurve),
    NurbsSurface(V1NurbsSurface),
    NurbsBrep(V1NurbsBrep),
    Document(Box<document::V1DocumentPayload>),
}

#[derive(Debug, Serialize)]
struct V1DirectRecord {
    id: String,
    source_offset: u64,
    typecode: u32,
    document_scale: PositiveReal,
    payload: V1DirectPayload,
}

impl V1DirectRecord {
    fn new(
        chunk: &crate::chunks::Chunk,
        document_scale: MillimeterScale,
        payload: V1DirectPayload,
    ) -> Self {
        Self {
            id: format!("rhino:legacy:v1-record#{}", v1_record_key(chunk)),
            source_offset: cadmpeg_core::decode::u64_from_index(chunk.header_start),
            typecode: chunk.typecode,
            document_scale: document_scale.positive(),
            payload,
        }
    }
}

fn malformed(error: &FramingError) -> CodecError {
    CodecError::Malformed(error.to_string())
}

fn geometry_error(error: crate::geometry_error::GeometryError) -> CodecError {
    match error {
        crate::geometry_error::GeometryError::Codec(error) => error,
        other => CodecError::Malformed(other.to_string()),
    }
}

fn v1_f64(reader: &mut BoundedReader<'_>, label: &str) -> Result<FiniteReal, CodecError> {
    crate::wire::read_finite(reader, label).map_err(|error| malformed(&error))
}

fn v1_count(
    reader: &mut BoundedReader<'_>,
    label: &str,
    maximum: usize,
) -> Result<usize, CodecError> {
    reader
        .checked_count(1, maximum)
        .map_err(|error| CodecError::malformed(format_args!("invalid V1 {label} count: {error}")))
}

fn v1_string(reader: &mut BoundedReader<'_>, label: &str) -> Result<V1String, CodecError> {
    let count = v1_count(reader, label, 1 << 20)?;
    let source = reader.take(count).map_err(|error| malformed(&error))?;

    Ok(V1String {
        text: String::from_utf8_lossy(source).into_owned(),
        bytes: source.to_vec().into(),
    })
}

fn v1_plane(reader: &mut BoundedReader<'_>) -> Result<V1Plane, CodecError> {
    let mut values = [FiniteReal::ZERO; 9];
    for value in &mut values {
        *value = v1_f64(reader, "plane coordinate")?;
    }
    Ok(V1Plane {
        origin: [values[0], values[1], values[2]],
        x_axis: [values[3], values[4], values[5]],
        y_axis: [values[6], values[7], values[8]],
    })
}

fn v1_points(
    reader: &mut BoundedReader<'_>,
    count: usize,
    label: &str,
) -> Result<Vec<[FiniteReal; 3]>, CodecError> {
    if count > reader.remaining() / 24 {
        return Err(CodecError::malformed(format_args!(
            "V1 {label} count exceeds the remaining bytes"
        )));
    }
    let mut points = Vec::<[FiniteReal; 3]>::new();
    for _ in 0..count {
        let mut point = [FiniteReal::ZERO; 3];
        for value in &mut point {
            *value = v1_f64(reader, label)?;
        }
        points.push(point);
    }
    Ok(points)
}

fn v1_annotation(
    data: &[u8],
    chunk: &crate::chunks::Chunk,
) -> Result<V1AnnotationPayload, CodecError> {
    let mut reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)
        .map_err(|error| malformed(&error))?;
    let version = reader.i32().map_err(|error| malformed(&error))?;
    match chunk.typecode {
        TCODE_TEXT_BLOCK => {
            if version != 1 && version != 2 {
                return Err(CodecError::malformed(format_args!(
                    "unsupported V1 text-block version {version}"
                )));
            }
            let type_flag = reader.i32().map_err(|error| malformed(&error))?;
            let plane = v1_plane(&mut reader)?;
            let user_text = v1_string(&mut reader, "text-block user text")?;
            let flags = reader.i32().map_err(|error| malformed(&error))?;
            let by_object = reader.i32().map_err(|error| malformed(&error))?;
            let face_name = v1_string(&mut reader, "text-block face name")?;
            let face_weight = reader.i32().map_err(|error| malformed(&error))?;
            let height = v1_f64(&mut reader, "text-block height")?;
            let version_one_extra = if version == 1 {
                Some([
                    v1_f64(&mut reader, "text-block version-1 extra")?,
                    v1_f64(&mut reader, "text-block version-1 extra")?,
                ])
            } else {
                None
            };
            reader.skip_remaining().map_err(|error| malformed(&error))?;
            Ok(V1AnnotationPayload::TextBlock(V1TextBlock {
                version,
                type_flag,
                plane,
                user_text,
                flags,
                by_object,
                face_name,
                face_weight,
                height,
                version_one_extra,
            }))
        }
        TCODE_ANNOTATION_LEADER => {
            if version != 1 {
                return Err(CodecError::malformed(format_args!(
                    "unsupported V1 leader version {version}"
                )));
            }
            let type_flag = reader.i32().map_err(|error| malformed(&error))?;
            let plane = v1_plane(&mut reader)?;
            let flags = reader.i32().map_err(|error| malformed(&error))?;
            let by_object = reader.i32().map_err(|error| malformed(&error))?;
            let count = v1_count(&mut reader, "leader point", 1 << 16)?;
            let points = v1_points(&mut reader, count, "leader point")?;
            reader.skip_remaining().map_err(|error| malformed(&error))?;
            Ok(V1AnnotationPayload::Leader(V1Leader {
                version,
                type_flag,
                plane,
                flags,
                by_object,
                points,
            }))
        }
        TCODE_LINEAR_DIMENSION => {
            if version != 1 {
                return Err(CodecError::malformed(format_args!(
                    "unsupported V1 linear-dimension version {version}"
                )));
            }
            let annotation_type = reader.i32().map_err(|error| malformed(&error))?;
            let plane = v1_plane(&mut reader)?;
            let points = v1_points(&mut reader, 11, "linear-dimension point")?;
            let user_text = v1_string(&mut reader, "linear-dimension user text")?;
            let default_text = v1_string(&mut reader, "linear-dimension default text")?;
            let user_positioned_text = reader.i32().map_err(|error| malformed(&error))?;
            let flags = reader.i32().map_err(|error| malformed(&error))?;
            let by_object = reader.i32().map_err(|error| malformed(&error))?;
            reader.skip_remaining().map_err(|error| malformed(&error))?;
            Ok(V1AnnotationPayload::LinearDimension(V1LinearDimension {
                version,
                annotation_type,
                plane,
                points,
                user_text,
                default_text,
                user_positioned_text,
                flags,
                by_object,
            }))
        }
        TCODE_ANGULAR_DIMENSION => {
            if version != 1 {
                return Err(CodecError::malformed(format_args!(
                    "unsupported V1 angular-dimension version {version}"
                )));
            }
            let annotation_type = reader.i32().map_err(|error| malformed(&error))?;
            let plane = v1_plane(&mut reader)?;
            let angle = v1_f64(&mut reader, "angular-dimension angle")?;
            let radius = v1_f64(&mut reader, "angular-dimension radius")?;
            let mut extension_distances = [FiniteReal::ZERO; 4];
            for value in &mut extension_distances {
                *value = v1_f64(&mut reader, "angular-dimension extension")?;
            }
            let points = v1_points(&mut reader, 5, "angular-dimension point")?;
            let user_text = v1_string(&mut reader, "angular-dimension user text")?;
            let default_text = v1_string(&mut reader, "angular-dimension default text")?;
            let user_positioned_text = reader.i32().map_err(|error| malformed(&error))?;
            let flags = reader.i32().map_err(|error| malformed(&error))?;
            let by_object = reader.i32().map_err(|error| malformed(&error))?;
            reader.skip_remaining().map_err(|error| malformed(&error))?;
            Ok(V1AnnotationPayload::AngularDimension(V1AngularDimension {
                version,
                annotation_type,
                plane,
                angle,
                radius,
                extension_distances,
                points,
                user_text,
                default_text,
                user_positioned_text,
                flags,
                by_object,
            }))
        }
        TCODE_RADIAL_DIMENSION => {
            if version != 1 {
                return Err(CodecError::malformed(format_args!(
                    "unsupported V1 radial-dimension version {version}"
                )));
            }
            let annotation_type = reader.i32().map_err(|error| malformed(&error))?;
            let plane = v1_plane(&mut reader)?;
            let points = v1_points(&mut reader, 5, "radial-dimension point")?;
            let user_text = v1_string(&mut reader, "radial-dimension user text")?;
            let default_text = v1_string(&mut reader, "radial-dimension default text")?;
            let user_positioned_text = reader.i32().map_err(|error| malformed(&error))?;
            let flags = reader.i32().map_err(|error| malformed(&error))?;
            let by_object = reader.i32().map_err(|error| malformed(&error))?;
            reader.skip_remaining().map_err(|error| malformed(&error))?;
            Ok(V1AnnotationPayload::RadialDimension(V1RadialDimension {
                version,
                annotation_type,
                plane,
                points,
                user_text,
                default_text,
                user_positioned_text,
                flags,
                by_object,
            }))
        }
        _ => Err(CodecError::malformed(format_args!(
            "typecode {:#010x} is not a V1 annotation",
            chunk.typecode
        ))),
    }
}

fn v1_record_key(chunk: &crate::chunks::Chunk) -> IdentityKey {
    let typecode = chunk.typecode.to_be_bytes();
    let header = chunk.header_start.to_be_bytes();
    IdentityKey::hex_byte(typecode[0])
        .with_hex_bytes(&typecode[1..])
        .dash(IdentityKey::hex_byte(header[0]).with_hex_bytes(&header[1..]))
}

fn v1_record_id(chunk: &crate::chunks::Chunk) -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "legacy", "record"),
        v1_record_key(chunk),
    )
}

/// What the reader keeps of the records of a V1 stream.
struct V1Records<'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    data: &'c [u8],
    retention: SourceRetention,
    typed: Vec<UnknownRecord>,
    opaque: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    diagnostics: Vec<String>,
}

impl V1Records<'_, '_> {
    fn retain(&mut self, chunk: &crate::chunks::Chunk) -> Result<UnknownRecord, CodecError> {
        self.ctx.charge_entities(1, "Rhino V1 source record")?;
        self.retention.record(
            self.ctx,
            v1_record_id(chunk),
            self.data,
            chunk.range(),
            "Rhino V1 source record bytes",
        )
    }

    fn keep_typed(&mut self, chunk: &crate::chunks::Chunk) -> Result<(), CodecError> {
        let record = self.retain(chunk)?;
        self.typed.push(record);
        Ok(())
    }

    fn keep_opaque(&mut self, chunk: &crate::chunks::Chunk) -> Result<(), CodecError> {
        let record = self.retain(chunk)?;
        self.opaque.push(record);
        Ok(())
    }

    fn give_up(
        &mut self,
        chunk: &crate::chunks::Chunk,
        cause: Cause,
        code: RhinoLossCode,
        message: std::fmt::Arguments<'_>,
    ) -> Result<(), CodecError> {
        self.keep_opaque(chunk)?;
        self.given_up.push(give_up_part(
            self.ctx,
            self.data,
            V1_RECORD_PART,
            chunk.range(),
            cause,
            format_args!("{}: {message}", code.kind()),
        )?);
        Ok(())
    }

    fn refuse(
        &mut self,
        chunk: &crate::chunks::Chunk,
        family: &str,
        error: CodecError,
    ) -> Result<(), CodecError> {
        if crate::loss::PartError::is_limit(&error) {
            return Err(error);
        }
        self.refuse_part(chunk, family, &error)
    }

    fn refuse_part(
        &mut self,
        chunk: &crate::chunks::Chunk,
        family: &str,
        error: &CodecError,
    ) -> Result<(), CodecError> {
        self.diagnostics.push(format!(
            "V1 {family} at offset {}: {error}",
            chunk.header_start
        ));
        self.give_up(
            chunk,
            Cause::Unreadable.of(error),
            RhinoLossCode::ObjectFamilyNotTransferred,
            format_args!("V1 {family} does not decode: {error}"),
        )
    }
}

fn count_v1_omission(omitted: &mut BTreeMap<u32, usize>, typecode: u32) -> Result<(), CodecError> {
    let entry = omitted.entry(typecode).or_default();
    *entry = entry
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("V1 omitted record count overflow"))?;
    Ok(())
}

/// Where the last child chunk of a V1 record may end: the shared checksum
/// after the record belongs to that child.
fn child_chunks_end(data: &[u8], end: usize) -> Result<usize, CodecError> {
    let available = data
        .len()
        .checked_sub(end)
        .ok_or(FramingError::OutOfBounds {
            offset: end,
            end,
            bound: data.len(),
        })
        .map_err(|error| malformed(&error))?;
    if available >= SHARED_CRC16_LEN {
        end.checked_add(SHARED_CRC16_LEN)
            .ok_or_else(|| CodecError::malformed("V1 child chunk end offset overflow"))
    } else {
        Ok(data.len())
    }
}

fn child_with_type(
    data: &[u8],
    range: std::ops::Range<usize>,
    typecode: u32,
) -> Result<Option<crate::chunks::Chunk>, CodecError> {
    let mut offset = range.start;
    let end = child_chunks_end(data, range.end)?;
    while offset < range.end {
        let chunk = chunk_at(data, offset, end, ArchiveVersion::V1, false)
            .map_err(|error| malformed(&error))?;
        if chunk.typecode == typecode {
            return Ok(Some(chunk));
        }
        offset = chunk.next_offset();
    }
    Ok(None)
}

fn legacy_spline(
    data: &[u8],
    range: std::ops::Range<usize>,
    scale: MillimeterScale,
) -> Result<NurbsCurve, CodecError> {
    let mut reader =
        BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))?;
    let dimension = reader.u8().map_err(|error| malformed(&error))?;
    if !matches!(dimension, 2 | 3) {
        return Err(CodecError::Malformed(
            "invalid V1 spline dimension".to_string(),
        ));
    }
    let rational = reader.u8().map_err(|error| malformed(&error))?;
    if rational > 2 {
        return Err(CodecError::Malformed(
            "invalid V1 spline rational flag".to_string(),
        ));
    }
    let order = usize::from(reader.u8().map_err(|error| malformed(&error))?);
    let cv_count = usize::from(reader.u16().map_err(|error| malformed(&error))?);
    if order < 2 || cv_count < order {
        return Err(CodecError::Malformed("invalid V1 spline shape".to_string()));
    }
    let closed = reader.u8().map_err(|error| malformed(&error))?;
    if closed > 2 {
        return Err(CodecError::Malformed(
            "invalid V1 spline closure".to_string(),
        ));
    }
    let _form = reader.u8().map_err(|error| malformed(&error))?;
    let bbox_bytes = usize::from(dimension)
        .checked_mul(16)
        .ok_or_else(|| CodecError::malformed("V1 spline bounds size overflow"))?;
    reader.skip(bbox_bytes).map_err(|error| malformed(&error))?;

    let clamped = if order > 2 {
        reader.u8().map_err(|error| malformed(&error))?
    } else {
        0
    };
    if clamped > 3 {
        return Err(CodecError::Malformed(
            "invalid V1 spline clamp flag".to_string(),
        ));
    }
    let knot_count = order
        .checked_add(cv_count)
        .and_then(|sum| sum.checked_sub(2))
        .ok_or_else(|| CodecError::malformed("V1 spline knot count overflow"))?;
    let mut stored_knots = Vec::<f64>::new();
    let first = reader.f64().map_err(|error| malformed(&error))?;
    stored_knots.push(first);
    if clamped & 1 != 0 {
        let start_clamp_end = order
            .checked_sub(2)
            .ok_or_else(|| CodecError::malformed("V1 spline order underflow"))?;
        while stored_knots.len() <= start_clamp_end {
            stored_knots.push(first);
        }
    }
    while stored_knots.len() < cv_count {
        stored_knots.push(reader.f64().map_err(|error| malformed(&error))?);
    }
    let last = stored_knots
        .last()
        .copied()
        .ok_or_else(|| CodecError::malformed("V1 spline has no stored knots"))?;
    if clamped & 2 != 0 {
        let remaining = knot_count
            .checked_sub(stored_knots.len())
            .ok_or_else(|| CodecError::malformed("V1 spline knot count underflow"))?;
        stored_knots.extend(std::iter::repeat_with(|| last).take(remaining));
    } else {
        while stored_knots.len() < knot_count {
            stored_knots.push(reader.f64().map_err(|error| malformed(&error))?);
        }
    }
    if order == 2 && cv_count == 2 && stored_knots[0] > stored_knots[1] {
        stored_knots[0] = -stored_knots[0];
        stored_knots[1] = -stored_knots[1];
    }
    let knots = crate::surfaces::reconstruct_knots(&stored_knots, order, cv_count)
        .map_err(geometry_error)?;
    let mut control_points = Vec::<Point3>::new();
    let mut weights = if rational != 0 {
        Some(Vec::<NonZeroReal>::new())
    } else {
        None
    };
    for _ in 0..cv_count {
        let x = reader.f64().map_err(|error| malformed(&error))?;
        let y = reader.f64().map_err(|error| malformed(&error))?;
        let z = if dimension == 3 {
            reader.f64().map_err(|error| malformed(&error))?
        } else {
            0.0
        };
        control_points.push(Point3::new(
            x * scale.value(),
            y * scale.value(),
            z * scale.value(),
        ));
        if let Some(weights) = &mut weights {
            let weight = reader.f64().map_err(|error| malformed(&error))?;
            weights
                .push(NonZeroReal::new(weight).ok_or_else(|| {
                    CodecError::Malformed("invalid V1 spline weight".to_string())
                })?);
        }
    }
    let degree = order
        .checked_sub(1)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| CodecError::Malformed("V1 spline degree overflow".to_string()))?;
    NurbsCurve::from_checked_lanes(degree, knots, control_points, weights, closed == 2)
        .map_err(|error| CodecError::Malformed(error.to_string()))
}

fn legacy_curve_segments(
    data: &[u8],
    range: std::ops::Range<usize>,
    scale: MillimeterScale,
) -> Result<Vec<NurbsCurve>, CodecError> {
    let stuff = child_with_type(data, range, TCODE_LEGACY_CRVSTUFF)?
        .ok_or_else(|| CodecError::Malformed("V1 curve has no curve-stuff chunk".to_string()))?;
    let mut reader = BoundedReader::new(data, stuff.body().start, stuff.body().end)
        .map_err(|error| malformed(&error))?;
    let dimension = reader.u8().map_err(|error| malformed(&error))?;
    if !matches!(dimension, 2 | 3) {
        return Err(CodecError::Malformed(
            "invalid V1 curve dimension".to_string(),
        ));
    }
    let closure = reader.u8().map_err(|error| malformed(&error))?;
    if !matches!(closure, 0 | 1 | 2 | 255) {
        return Err(CodecError::Malformed(
            "invalid V1 curve closure".to_string(),
        ));
    }
    let count = reader.u16().map_err(|error| malformed(&error))?;
    if count == 0 {
        return Err(CodecError::Malformed("empty V1 curve".to_string()));
    }
    let count = usize::from(count);
    let bbox_bytes = usize::from(dimension)
        .checked_mul(16)
        .ok_or_else(|| CodecError::malformed("V1 curve bounds size overflow"))?;
    reader.skip(bbox_bytes).map_err(|error| malformed(&error))?;
    if count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 curve segment count exceeds the remaining bytes".to_string(),
        ));
    }
    let mut segments = Vec::new();
    for _ in 0..count {
        let spline = chunk_at(
            data,
            reader.position(),
            stuff.body().end,
            ArchiveVersion::V1,
            false,
        )
        .map_err(|error| malformed(&error))?;
        if spline.typecode != TCODE_LEGACY_SPL {
            return Err(CodecError::Malformed(
                "V1 curve segment is not a spline".to_string(),
            ));
        }
        let spline_stuff = child_with_type(data, spline.body().clone(), TCODE_LEGACY_SPLSTUFF)?
            .ok_or_else(|| {
                CodecError::Malformed("V1 spline has no spline-stuff chunk".to_string())
            })?;
        segments.push(legacy_spline(data, spline_stuff.body(), scale)?);
        reader
            .advance_past(&spline)
            .map_err(|error| malformed(&error))?;
    }
    Ok(segments)
}

fn legacy_curve(
    data: &[u8],
    range: std::ops::Range<usize>,
    scale: MillimeterScale,
) -> Result<NurbsJoin, CodecError> {
    let offset = range.start;
    let segments = legacy_curve_segments(data, range, scale)?;
    crate::nurbs_join::join_nurbs_segments(&segments, offset).map_err(geometry_error)
}

fn nested_chunk(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    typecode: u32,
) -> Result<crate::chunks::Chunk, CodecError> {
    let chunk = crate::chunks::long_chunk_at(
        data,
        reader.position(),
        reader.end(),
        ArchiveVersion::V1,
        typecode,
        format!(
            "expected V1 nested chunk {typecode:#010x} at offset {}",
            reader.position()
        ),
    )
    .map_err(|error| malformed(&error))?;
    reader
        .advance_past(&chunk)
        .map_err(|error| malformed(&error))?;
    Ok(chunk)
}

fn nested_stuff(
    data: &[u8],
    range: std::ops::Range<usize>,
    wrapper_type: u32,
    stuff_type: u32,
) -> Result<crate::chunks::Chunk, CodecError> {
    child_with_type(data, range, stuff_type)?.ok_or_else(|| {
        CodecError::malformed(format_args!(
            "V1 wrapper {wrapper_type:#010x} has no stuff chunk"
        ))
    })
}

fn v1_i32_array(reader: &mut BoundedReader<'_>, label: &str) -> Result<Vec<i32>, CodecError> {
    let count = v1_count(reader, label, 1 << 20)?;
    if count > reader.remaining() / 4 {
        return Err(CodecError::malformed(format_args!(
            "V1 {label} count exceeds the remaining bytes"
        )));
    }
    let mut values = Vec::<i32>::new();
    for _ in 0..count {
        values.push(reader.i32().map_err(|error| malformed(&error))?);
    }
    Ok(values)
}

fn v1_point3(reader: &mut BoundedReader<'_>, label: &str) -> Result<[FiniteReal; 3], CodecError> {
    Ok([
        v1_f64(reader, label)?,
        v1_f64(reader, label)?,
        v1_f64(reader, label)?,
    ])
}

fn v1_interval(reader: &mut BoundedReader<'_>, label: &str) -> Result<[FiniteReal; 2], CodecError> {
    Ok([v1_f64(reader, label)?, v1_f64(reader, label)?])
}

fn v1_nurbs_curve_data(
    data: &[u8],
    range: std::ops::Range<usize>,
) -> Result<V1NurbsCurve, CodecError> {
    let mut reader =
        BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))?;
    let wire_version = reader.i32().map_err(|error| malformed(&error))?;
    let version = wire_version & !0x100;
    if version != 100 && version != 101 {
        return Err(CodecError::malformed(format_args!(
            "unsupported RhinoIO V1 NURBS curve version {wire_version}"
        )));
    }
    let dimension = reader.i32().map_err(|error| malformed(&error))?;
    if !(1..=1 << 10).contains(&dimension) {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS curve dimension".to_string(),
        ));
    }
    let rational = match reader.i32().map_err(|error| malformed(&error))? {
        0 => false,
        1 => true,
        value => {
            return Err(CodecError::malformed(format_args!(
                "invalid RhinoIO V1 NURBS curve rational flag {value}"
            )));
        }
    };
    let order = reader.i32().map_err(|error| malformed(&error))?;
    if order < 2 {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS curve order".to_string(),
        ));
    }
    let control_count = reader.i32().map_err(|error| malformed(&error))?;
    if control_count < order {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS curve control count".to_string(),
        ));
    }
    let flag = reader.i32().map_err(|error| malformed(&error))?;
    if flag != 0 {
        return Err(CodecError::malformed(format_args!(
            "invalid RhinoIO V1 NURBS curve flag {flag}"
        )));
    }
    let knot_count = order
        .checked_add(control_count)
        .and_then(|sum| sum.checked_sub(2))
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| CodecError::Malformed("V1 NURBS curve knot count overflow".to_string()))?;
    if knot_count > 1 << 20 {
        return Err(CodecError::Malformed(
            "V1 NURBS curve knot count exceeds limit".to_string(),
        ));
    }
    if knot_count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 NURBS curve knots exceed the remaining bytes".to_string(),
        ));
    }
    let mut knots = Vec::<FiniteReal>::new();
    for _ in 0..knot_count {
        knots.push(v1_f64(&mut reader, "NURBS curve knot")?);
    }
    let control_count = usize::try_from(control_count)
        .map_err(|_| CodecError::Malformed("V1 NURBS curve control count overflow".to_string()))?;
    let value_width = usize::try_from(dimension)
        .ok()
        .and_then(|width| width.checked_add(usize::from(rational)))
        .ok_or_else(|| CodecError::Malformed("V1 NURBS curve dimension overflow".to_string()))?;
    let value_count = control_count
        .checked_mul(value_width)
        .filter(|count| *count <= 1 << 20)
        .ok_or_else(|| CodecError::Malformed("V1 NURBS curve values exceed limit".to_string()))?;
    if value_count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 NURBS curve controls exceed the remaining bytes".to_string(),
        ));
    }
    let mut control_values = Vec::<Vec<FiniteReal>>::new();
    for _ in 0..control_count {
        let mut values = Vec::<FiniteReal>::new();
        for _ in 0..value_width {
            values.push(v1_f64(&mut reader, "NURBS curve control value")?);
        }
        control_values.push(values);
    }
    let read_values = control_values.iter().map(Vec::len).sum::<usize>();
    if read_values != value_count {
        return Err(CodecError::malformed(format_args!(
            "V1 NURBS curve declares {value_count} control values and carries {read_values}"
        )));
    }
    reader.skip_remaining().map_err(|error| malformed(&error))?;
    Ok(V1NurbsCurve {
        wire_version,
        version,
        dimension,
        rational,
        order,
        knots,
        control_values,
    })
}

fn v1_nurbs_surface_data(
    data: &[u8],
    range: std::ops::Range<usize>,
) -> Result<V1NurbsSurface, CodecError> {
    let mut reader =
        BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))?;
    let wire_version = reader.i32().map_err(|error| malformed(&error))?;
    let version = wire_version & !0x100;
    if version != 100 && version != 101 {
        return Err(CodecError::malformed(format_args!(
            "unsupported RhinoIO V1 NURBS surface version {wire_version}"
        )));
    }
    let dimension = reader.i32().map_err(|error| malformed(&error))?;
    if !(1..=1 << 10).contains(&dimension) {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS surface dimension".to_string(),
        ));
    }
    let rational = match reader.i32().map_err(|error| malformed(&error))? {
        0 => false,
        1 => true,
        value => {
            return Err(CodecError::malformed(format_args!(
                "invalid RhinoIO V1 NURBS surface rational flag {value}"
            )));
        }
    };
    let orders = [
        reader.i32().map_err(|error| malformed(&error))?,
        reader.i32().map_err(|error| malformed(&error))?,
    ];
    if orders.iter().any(|order| *order < 2) {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS surface order".to_string(),
        ));
    }
    let control_counts = [
        reader.i32().map_err(|error| malformed(&error))?,
        reader.i32().map_err(|error| malformed(&error))?,
    ];
    if control_counts
        .iter()
        .zip(orders)
        .any(|(count, order)| *count < order)
    {
        return Err(CodecError::Malformed(
            "invalid RhinoIO V1 NURBS surface control count".to_string(),
        ));
    }
    let flag = reader.i32().map_err(|error| malformed(&error))?;
    if flag != 0 {
        return Err(CodecError::malformed(format_args!(
            "invalid RhinoIO V1 NURBS surface flag {flag}"
        )));
    }
    let knot_counts = [
        orders[0]
            .checked_add(control_counts[0])
            .and_then(|sum| sum.checked_sub(2))
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| CodecError::Malformed("V1 U knot count overflow".to_string()))?,
        orders[1]
            .checked_add(control_counts[1])
            .and_then(|sum| sum.checked_sub(2))
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| CodecError::Malformed("V1 V knot count overflow".to_string()))?,
    ];
    if knot_counts.iter().any(|count| *count > 1 << 20) {
        return Err(CodecError::Malformed(
            "V1 NURBS surface knot count exceeds limit".to_string(),
        ));
    }
    if knot_counts[0] > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 NURBS surface U knots exceed the remaining bytes".to_string(),
        ));
    }
    let mut u_knots = Vec::<FiniteReal>::new();
    for _ in 0..knot_counts[0] {
        u_knots.push(v1_f64(&mut reader, "NURBS surface U knot")?);
    }
    if knot_counts[1] > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 NURBS surface V knots exceed the remaining bytes".to_string(),
        ));
    }
    let mut v_knots = Vec::<FiniteReal>::new();
    for _ in 0..knot_counts[1] {
        v_knots.push(v1_f64(&mut reader, "NURBS surface V knot")?);
    }
    let u_count = usize::try_from(control_counts[0])
        .map_err(|_| CodecError::Malformed("V1 U control count overflow".to_string()))?;
    let v_count = usize::try_from(control_counts[1])
        .map_err(|_| CodecError::Malformed("V1 V control count overflow".to_string()))?;
    let value_width = usize::try_from(dimension)
        .ok()
        .and_then(|width| width.checked_add(usize::from(rational)))
        .ok_or_else(|| CodecError::Malformed("V1 NURBS surface dimension overflow".to_string()))?;
    let pole_count = u_count
        .checked_mul(v_count)
        .filter(|count| {
            count
                .checked_mul(value_width)
                .is_some_and(|size| size <= 1 << 20)
        })
        .ok_or_else(|| CodecError::Malformed("V1 NURBS surface values exceed limit".to_string()))?;
    let value_count = pole_count.checked_mul(value_width).ok_or_else(|| {
        CodecError::NotImplemented("V1 NURBS surface values exceed address space".to_string())
    })?;
    if value_count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 NURBS surface controls exceed the remaining bytes".to_string(),
        ));
    }
    let mut control_values = Vec::<Vec<FiniteReal>>::new();
    for _ in 0..pole_count {
        let mut values = Vec::<FiniteReal>::new();
        for _ in 0..value_width {
            values.push(v1_f64(&mut reader, "NURBS surface control value")?);
        }
        control_values.push(values);
    }
    reader.skip_remaining().map_err(|error| malformed(&error))?;
    Ok(V1NurbsSurface {
        wire_version,
        version,
        dimension,
        rational,
        orders,
        control_counts,
        u_knots,
        v_knots,
        control_values,
    })
}

fn v1_nurbs_curve_group(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
) -> Result<V1NurbsCurveGroup, CodecError> {
    let segment_count = v1_count(reader, "Brep curve segment", 1 << 16)?;
    if segment_count == 0 {
        return Err(CodecError::Malformed(
            "V1 RhinoIO Brep curve has no segments".to_string(),
        ));
    }
    if segment_count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 Brep curve segments exceed the remaining bytes".to_string(),
        ));
    }
    let mut segments = Vec::<V1NurbsCurve>::new();
    for _ in 0..segment_count {
        let object = nested_chunk(data, reader, TCODE_RHINOIO_OBJECT_NURBS_CURVE)?;
        segments.push(v1_nurbs_object(data, object.body(), v1_nurbs_curve_data)?);
    }
    Ok(V1NurbsCurveGroup { segments })
}

fn v1_nurbs_brep(data: &[u8], chunk: &crate::chunks::Chunk) -> Result<V1NurbsBrep, CodecError> {
    let mut outer = BoundedReader::new(data, chunk.body().start, chunk.body().end)
        .map_err(|error| malformed(&error))?;
    let data_chunk = nested_chunk(data, &mut outer, TCODE_RHINOIO_OBJECT_DATA)?;
    let mut reader = BoundedReader::new(data, data_chunk.body().start, data_chunk.body().end)
        .map_err(|error| malformed(&error))?;
    let wire_version = reader.i32().map_err(|error| malformed(&error))?;
    if wire_version != 100 && wire_version != 101 {
        return Err(CodecError::malformed(format_args!(
            "unsupported RhinoIO V1 Brep version {wire_version}"
        )));
    }

    let curve_count = v1_count(&mut reader, "Brep 2D curve", 1 << 16)?;
    if curve_count == 0 {
        return Err(CodecError::Malformed(
            "V1 RhinoIO Brep has no 2D curves".to_string(),
        ));
    }
    if curve_count > reader.remaining() / 4 {
        return Err(CodecError::Malformed(
            "V1 Brep 2D curves exceed the remaining bytes".to_string(),
        ));
    }
    let mut curves_2d = Vec::<V1NurbsCurveGroup>::new();
    for _ in 0..curve_count {
        curves_2d.push(v1_nurbs_curve_group(data, &mut reader)?);
    }

    let curve_count = v1_count(&mut reader, "Brep 3D curve", 1 << 16)?;
    if curve_count == 0 {
        return Err(CodecError::Malformed(
            "V1 RhinoIO Brep has no 3D curves".to_string(),
        ));
    }
    if curve_count > reader.remaining() / 4 {
        return Err(CodecError::Malformed(
            "V1 Brep 3D curves exceed the remaining bytes".to_string(),
        ));
    }
    let mut curves_3d = Vec::<V1NurbsCurveGroup>::new();
    for _ in 0..curve_count {
        curves_3d.push(v1_nurbs_curve_group(data, &mut reader)?);
    }

    let surface_count = v1_count(&mut reader, "Brep surface", 1 << 16)?;
    if surface_count == 0 {
        return Err(CodecError::Malformed(
            "V1 RhinoIO Brep has no surfaces".to_string(),
        ));
    }
    if surface_count > reader.remaining() / 8 {
        return Err(CodecError::Malformed(
            "V1 Brep surfaces exceed the remaining bytes".to_string(),
        ));
    }
    let mut surfaces = Vec::<V1NurbsSurface>::new();
    for _ in 0..surface_count {
        let object = nested_chunk(data, &mut reader, TCODE_RHINOIO_OBJECT_NURBS_SURFACE)?;
        surfaces.push(v1_nurbs_object(data, object.body(), v1_nurbs_surface_data)?);
    }

    let vertex_count = v1_count(&mut reader, "Brep vertex", 1 << 20)?;
    let mut vertices = Vec::<V1BrepVertex>::new();
    for _ in 0..vertex_count {
        vertices.push(V1BrepVertex {
            index: reader.i32().map_err(|error| malformed(&error))?,
            point: v1_point3(&mut reader, "Brep vertex point")?,
            edge_indices: v1_i32_array(&mut reader, "Brep vertex edge")?,
            tolerance: v1_f64(&mut reader, "Brep vertex tolerance")?,
        });
    }

    let edge_count = v1_count(&mut reader, "Brep edge", 1 << 20)?;
    let mut edges = Vec::<V1BrepEdge>::new();
    for _ in 0..edge_count {
        edges.push(V1BrepEdge {
            index: reader.i32().map_err(|error| malformed(&error))?,
            curve_3d_index: reader.i32().map_err(|error| malformed(&error))?,
            domain: v1_interval(&mut reader, "Brep edge domain")?,
            vertex_indices: [
                reader.i32().map_err(|error| malformed(&error))?,
                reader.i32().map_err(|error| malformed(&error))?,
            ],
            trim_indices: v1_i32_array(&mut reader, "Brep edge trim")?,
            tolerance: v1_f64(&mut reader, "Brep edge tolerance")?,
        });
    }

    let trim_count = v1_count(&mut reader, "Brep trim", 1 << 20)?;
    let mut trims = Vec::<V1BrepTrim>::new();
    for _ in 0..trim_count {
        trims.push(V1BrepTrim {
            index: reader.i32().map_err(|error| malformed(&error))?,
            curve_2d_index: reader.i32().map_err(|error| malformed(&error))?,
            domain: v1_interval(&mut reader, "Brep trim domain")?,
            edge_index: reader.i32().map_err(|error| malformed(&error))?,
            vertex_indices: [
                reader.i32().map_err(|error| malformed(&error))?,
                reader.i32().map_err(|error| malformed(&error))?,
            ],
            reversed_3d: reader.i32().map_err(|error| malformed(&error))? != 0,
            trim_type: reader.i32().map_err(|error| malformed(&error))?,
            iso: reader.i32().map_err(|error| malformed(&error))?,
            loop_index: reader.i32().map_err(|error| malformed(&error))?,
            tolerances: [
                v1_f64(&mut reader, "Brep trim tolerance")?,
                v1_f64(&mut reader, "Brep trim tolerance")?,
            ],
            old_points: [
                v1_point3(&mut reader, "Brep trim old point")?,
                v1_point3(&mut reader, "Brep trim old point")?,
            ],
            tolerance_2d: v1_f64(&mut reader, "Brep trim 2D tolerance")?,
            tolerance_3d: v1_f64(&mut reader, "Brep trim 3D tolerance")?,
        });
    }

    let loop_count = v1_count(&mut reader, "Brep loop", 1 << 20)?;
    let mut loops = Vec::<V1BrepLoop>::new();
    for _ in 0..loop_count {
        loops.push(V1BrepLoop {
            index: reader.i32().map_err(|error| malformed(&error))?,
            trim_indices: v1_i32_array(&mut reader, "Brep loop trim")?,
            loop_type: reader.i32().map_err(|error| malformed(&error))?,
            face_index: reader.i32().map_err(|error| malformed(&error))?,
        });
    }

    let face_count = v1_count(&mut reader, "Brep face", 1 << 20)?;
    let mut faces = Vec::<V1BrepFace>::new();
    for _ in 0..face_count {
        faces.push(V1BrepFace {
            index: reader.i32().map_err(|error| malformed(&error))?,
            loop_indices: v1_i32_array(&mut reader, "Brep face loop")?,
            surface_index: reader.i32().map_err(|error| malformed(&error))?,
            reversed: reader.i32().map_err(|error| malformed(&error))? != 0,
        });
    }
    let bbox = [
        v1_point3(&mut reader, "Brep bounding box")?,
        v1_point3(&mut reader, "Brep bounding box")?,
    ];
    reader.skip_remaining().map_err(|error| malformed(&error))?;
    outer.skip_remaining().map_err(|error| malformed(&error))?;
    Ok(V1NurbsBrep {
        wire_version,
        curves_2d,
        curves_3d,
        surfaces,
        vertices,
        edges,
        trims,
        loops,
        faces,
        bbox,
    })
}

fn v1_direct_record(
    data: &[u8],
    chunk: &crate::chunks::Chunk,
    document_scale: MillimeterScale,
) -> Result<V1DirectRecord, CodecError> {
    let payload = match chunk.typecode {
        TCODE_TEXT_BLOCK
        | TCODE_ANNOTATION_LEADER
        | TCODE_LINEAR_DIMENSION
        | TCODE_ANGULAR_DIMENSION
        | TCODE_RADIAL_DIMENSION => V1DirectPayload::Annotation(v1_annotation(data, chunk)?),
        TCODE_RHINOIO_OBJECT_NURBS_CURVE => V1DirectPayload::NurbsCurve(v1_nurbs_object(
            data,
            chunk.body().clone(),
            v1_nurbs_curve_data,
        )?),
        TCODE_RHINOIO_OBJECT_NURBS_SURFACE => V1DirectPayload::NurbsSurface(v1_nurbs_object(
            data,
            chunk.body().clone(),
            v1_nurbs_surface_data,
        )?),
        TCODE_RHINOIO_OBJECT_BREP => V1DirectPayload::NurbsBrep(v1_nurbs_brep(data, chunk)?),
        _ => {
            return Err(CodecError::malformed(format_args!(
                "unsupported V1 direct typecode {:#010x}",
                chunk.typecode
            )));
        }
    };
    Ok(V1DirectRecord::new(chunk, document_scale, payload))
}

fn legacy_surface(
    data: &[u8],
    range: std::ops::Range<usize>,
    scale: MillimeterScale,
) -> Result<NurbsSurface, CodecError> {
    let stuff = nested_stuff(data, range, TCODE_LEGACY_SRF, TCODE_LEGACY_SRFSTUFF)?;
    let mut reader = BoundedReader::new(data, stuff.body().start, stuff.body().end)
        .map_err(|error| malformed(&error))?;
    let dimension = usize::from(reader.u8().map_err(|error| malformed(&error))?);
    if !matches!(dimension, 2 | 3) {
        return Err(CodecError::Malformed(
            "invalid V1 surface dimension".to_string(),
        ));
    }
    let _form = reader.u8().map_err(|error| malformed(&error))?;
    let read_order = |reader: &mut BoundedReader<'_>| -> Result<usize, CodecError> {
        usize::from(reader.u8().map_err(|error| malformed(&error))?)
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("V1 surface order overflow".to_string()))
    };
    let orders = [read_order(&mut reader)?, read_order(&mut reader)?];
    if orders.iter().any(|order| *order < 2) {
        return Err(CodecError::Malformed(
            "invalid V1 surface order".to_string(),
        ));
    }
    let read_count = |order: usize, reader: &mut BoundedReader<'_>| -> Result<usize, CodecError> {
        let spans = usize::from(reader.u16().map_err(|error| malformed(&error))?);
        order
            .checked_sub(1)
            .and_then(|degree| degree.checked_add(spans))
            .ok_or_else(|| CodecError::Malformed("V1 surface pole count overflow".to_string()))
    };
    let counts = [
        read_count(orders[0], &mut reader)?,
        read_count(orders[1], &mut reader)?,
    ];
    if counts[0] < orders[0] || counts[1] < orders[1] {
        return Err(CodecError::Malformed(
            "invalid V1 surface pole count".to_string(),
        ));
    }
    let rational_modes = [
        reader.u8().map_err(|error| malformed(&error))?,
        reader.u8().map_err(|error| malformed(&error))?,
    ];
    if rational_modes.iter().any(|mode| *mode > 2) {
        return Err(CodecError::Malformed(
            "invalid V1 surface rational flag".to_string(),
        ));
    }
    let rational_mode = rational_modes
        .into_iter()
        .rfind(|mode| *mode != 0)
        .unwrap_or(0);
    let closed = [
        reader.u8().map_err(|error| malformed(&error))?,
        reader.u8().map_err(|error| malformed(&error))?,
    ];
    if closed.iter().any(|value| *value > 2) {
        return Err(CodecError::Malformed(
            "invalid V1 surface closure flag".to_string(),
        ));
    }
    let singular = [
        reader.u8().map_err(|error| malformed(&error))?,
        reader.u8().map_err(|error| malformed(&error))?,
    ];
    if singular.iter().any(|value| *value > 3) {
        return Err(CodecError::Malformed(
            "invalid V1 surface singular flag".to_string(),
        ));
    }
    let bbox_bytes = dimension
        .checked_mul(16)
        .ok_or_else(|| CodecError::Malformed("V1 surface bounds size overflow".to_string()))?;
    reader.skip(bbox_bytes).map_err(|error| malformed(&error))?;
    let knot_count = |order: usize, count: usize| -> Result<usize, CodecError> {
        order
            .checked_add(count)
            .and_then(|sum| sum.checked_sub(2))
            .ok_or_else(|| CodecError::Malformed("V1 surface knot count overflow".to_string()))
    };
    let u_count = knot_count(orders[0], counts[0])?;
    let v_count = knot_count(orders[1], counts[1])?;
    let mut stored_u = Vec::<f64>::new();
    for _ in 0..u_count {
        stored_u.push(reader.f64().map_err(|error| malformed(&error))?);
    }
    let mut stored_v = Vec::<f64>::new();
    for _ in 0..v_count {
        stored_v.push(reader.f64().map_err(|error| malformed(&error))?);
    }
    let u_knots = crate::surfaces::reconstruct_knots(&stored_u, orders[0], counts[0])
        .map_err(geometry_error)?;
    let v_knots = crate::surfaces::reconstruct_knots(&stored_v, orders[1], counts[1])
        .map_err(geometry_error)?;
    let pole_count = counts[0].checked_mul(counts[1]).ok_or_else(|| {
        CodecError::NotImplemented("V1 surface pole count exceeds address space".to_string())
    })?;
    let mut control_points = Vec::<FinitePoint3>::new();
    let mut weights = if rational_mode != 0 {
        Some(Vec::<NonZeroReal>::new())
    } else {
        None
    };
    for _ in 0..pole_count {
        let mut coordinates = [0.0_f64; 3];
        for coordinate in coordinates.iter_mut().take(dimension) {
            *coordinate = reader.f64().map_err(|error| malformed(&error))?;
        }
        let weight = if rational_mode == 0 {
            1.0
        } else {
            reader.f64().map_err(|error| malformed(&error))?
        };
        let weight = NonZeroReal::new(weight)
            .ok_or_else(|| CodecError::Malformed("invalid V1 surface weight".to_string()))?;
        let divisor = if rational_mode == 2 {
            weight.get()
        } else {
            1.0
        };
        let coordinate = |index: usize| coordinates[index] / divisor;
        let point = Point3::new(
            coordinate(0) * scale.value(),
            coordinate(1) * scale.value(),
            coordinate(2) * scale.value(),
        );
        let point = FinitePoint3::new(point)
            .ok_or_else(|| CodecError::Malformed("invalid V1 surface pole".to_string()))?;
        control_points.push(point);
        if let Some(weights) = &mut weights {
            weights.push(weight);
        }
    }
    let row_len = counts[1];

    let degree = |order: usize| -> Result<u32, CodecError> {
        order
            .checked_sub(1)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| CodecError::Malformed("V1 surface degree overflow".to_string()))
    };
    NurbsSurface::from_checked_lanes(
        NurbsSurfaceAxis::new(degree(orders[0])?, u_knots, closed[0] == 2),
        NurbsSurfaceAxis::new(degree(orders[1])?, v_knots, closed[1] == 2),
        NurbsSurfaceLanes::new(
            control_points.chunks(row_len).map(<[_]>::to_vec).collect(),
            weights.map(|values| values.chunks(row_len).map(<[_]>::to_vec).collect()),
        ),
        false,
    )
    .map_err(|error| CodecError::Malformed(error.to_string()))
}

fn curve_domain(curve: &NurbsCurve) -> Result<[f64; 2], CodecError> {
    nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        .ok_or_else(|| CodecError::malformed("V1 curve domain is not finite and ordered"))
}

fn curve_interval(curve: &NurbsCurve) -> Result<Interval, CodecError> {
    FiniteVector::new(curve_domain(curve)?)
        .map(Interval)
        .ok_or_else(|| CodecError::malformed("V1 curve domain is not finite"))
}

fn curve_ends(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
) -> Result<[FinitePoint3; 2], CodecError> {
    let [start, end] = curve_domain(curve)?;
    let point = |parameter| {
        finite_or_refusal(nurbs_curve_point_at(ctx, curve, parameter))?
            .ok_or_else(|| CodecError::malformed("V1 curve has no finite end point"))
    };
    Ok([point(start)?, point(end)?])
}

fn curve_carrier(joined: NurbsJoin) -> RawBrepCarrier {
    RawBrepCarrier::Decoded(DecodedGeometry::Curve {
        curve: DecodedCurve::Leaf {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(joined.curve)),
            source: if joined.computed {
                LeafSource::Joined
            } else {
                LeafSource::Stored
            },
            warnings: joined.warnings,
        },
    })
}

fn surface_carrier(surface: NurbsSurface) -> RawBrepCarrier {
    RawBrepCarrier::Decoded(DecodedGeometry::Surface {
        surface: DecodedSurface::Typed {
            geometry: TypedSurface::Nurbs(surface),
        },
        warnings: Diagnostics::new(),
    })
}

fn next_index(len: usize) -> Result<i32, CodecError> {
    i32::try_from(len).map_err(|_| CodecError::malformed("V1 Brep table index overflow"))
}

fn stated_tolerance(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

struct LegacyBrepReader<'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    data: &'c [u8],
    scale: MillimeterScale,
    brep: RawBrep,
    edge_curves: Vec<LegacyEdgeCurve>,
    mated: Vec<PairedTrim>,
    warnings: Diagnostics,
}

type EdgeCurveSlot = (LegacyEdgeCurve, Option<RawBrepCarrier>);

/// A trim that a pairing list counts. A trim of a face that was given up has no
/// record; it keeps the edge curve that it stores.
struct PairedTrim {
    record: Option<usize>,
    spare: Option<EdgeCurveSlot>,
}

/// A face whose trims are all counted. `fault` is the first part of it that does
/// not read.
struct LegacyFace {
    reversed_surface: bool,
    seams: Vec<usize>,
    surface: Option<NurbsSurface>,
    loops: Vec<i32>,
    fault: Option<CodecError>,
    source_range: Range<usize>,
}

/// Keeps the first error in `fault`. A resource limit ends the record.
fn sound<T>(
    read: Result<T, CodecError>,
    fault: &mut Option<CodecError>,
) -> Result<Option<T>, CodecError> {
    match crate::loss::admit_non_resource(read)? {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            fault.get_or_insert(error);
            Ok(None)
        }
    }
}

impl LegacyBrepReader<'_, '_> {
    /// Reads a trim. Its kind and its place are counted also where the rest of
    /// it does not read.
    fn trim(
        &mut self,
        range: Range<usize>,
        loop_index: i32,
        fault: &mut Option<CodecError>,
    ) -> Result<(), CodecError> {
        let stuff = nested_stuff(self.data, range, TCODE_LEGACY_TRM, TCODE_LEGACY_TRMSTUFF)?;
        let mut reader = BoundedReader::new(self.data, stuff.body().start, stuff.body().end)
            .map_err(|error| malformed(&error))?;
        let flags = reader.u8().map_err(|error| malformed(&error))?;
        let trim_type = if flags & 2 != 0 {
            RawTrimKind::Seam
        } else if flags & 4 != 0 {
            RawTrimKind::Mated
        } else {
            RawTrimKind::Unknown
        };
        if trim_type == RawTrimKind::Mated {
            self.mated.push(PairedTrim {
                record: Some(self.brep.trims.len()),
                spare: None,
            });
        }
        let first_edge = self.edge_curves.len();
        let read = self.trim_record(&mut reader, flags, trim_type, loop_index, stuff.range());
        if sound(read, fault)?.is_none() {
            let spare = self.take_edge_curve(first_edge);
            if let Some(slot) = self
                .mated
                .last_mut()
                .filter(|_| trim_type == RawTrimKind::Mated)
            {
                *slot = PairedTrim {
                    record: None,
                    spare,
                };
            }
        }
        Ok(())
    }

    fn trim_record(
        &mut self,
        reader: &mut BoundedReader<'_>,
        flags: u8,
        trim_type: RawTrimKind,
        loop_index: i32,
        source_range: Range<usize>,
    ) -> Result<(), CodecError> {
        let reversed_3d = reader.i32().map_err(|error| malformed(&error))? != 0;
        let _continuity = reader.i32().map_err(|error| malformed(&error))?;
        let _monotonicity = reader.i32().map_err(|error| malformed(&error))?;
        let tolerance_3d = reader.f64().map_err(|error| malformed(&error))? * self.scale.value();
        let tolerance_2d = reader.f64().map_err(|error| malformed(&error))?;
        let [tolerance_2d, tolerance_3d] = [tolerance_2d, tolerance_3d].map(stated_tolerance);
        let wrapper = nested_chunk(self.data, reader, TCODE_LEGACY_CRV)?;
        let edge = if flags & 1 != 0 {
            let wrapper = nested_chunk(self.data, reader, TCODE_LEGACY_CRV)?;
            let joined = legacy_curve(self.data, wrapper.body(), self.scale)?;
            let edge_curve = LegacyEdgeCurve {
                offset: wrapper.header_start,
                domain: curve_interval(&joined.curve)?,
                endpoints: curve_ends(self.ctx, &joined.curve)?.map(|point| {
                    let point = point.get();
                    [point.x, point.y, point.z]
                }),
            };
            Some(self.add_edge_curve((edge_curve, Some(curve_carrier(joined))))?)
        } else {
            None
        };
        let pcurve = legacy_curve(self.data, wrapper.body(), MillimeterScale::IDENTITY)?;
        let domain = curve_interval(&pcurve.curve)?;
        let index = next_index(self.brep.trims.len())?;
        self.brep.c2.push(Some(curve_carrier(pcurve)));
        self.brep.trims.push(RawBrepTrim {
            index,
            curve: Some(index),
            proxy_domain: domain,
            edge,
            vertices: [-1, -1],
            reversed_3d,
            trim_type,
            iso: RawTrimIso::None,
            loop_index,
            tolerances: [tolerance_2d; 2],
            domain,
            proxy_reversed: false,
            reserved: Vec::new(),
            legacy_tolerances: [tolerance_2d, tolerance_3d],
            source_range,
        });
        Ok(())
    }

    fn add_edge_curve(&mut self, (curve, carrier): EdgeCurveSlot) -> Result<i32, CodecError> {
        let edge = next_index(self.edge_curves.len())?;
        self.edge_curves.push(curve);
        self.brep.c3.push(carrier);
        Ok(edge)
    }

    fn take_edge_curve(&mut self, edge: usize) -> Option<EdgeCurveSlot> {
        Some((
            self.edge_curves.get(edge)?.clone(),
            self.brep.c3.get_mut(edge)?.take(),
        ))
    }

    fn boundary(
        &mut self,
        range: Range<usize>,
        face: i32,
        fault: &mut Option<CodecError>,
    ) -> Result<i32, CodecError> {
        let stuff = nested_stuff(self.data, range, TCODE_LEGACY_BND, TCODE_LEGACY_BNDSTUFF)?;
        let mut reader = BoundedReader::new(self.data, stuff.body().start, stuff.body().end)
            .map_err(|error| malformed(&error))?;
        let count = reader.i32().map_err(|error| malformed(&error))?;
        let loop_type =
            RawLoopKind::from_boundary_type(reader.i32().map_err(|error| malformed(&error))?)
                .ok_or_else(|| CodecError::malformed("invalid V1 boundary type"));
        let loop_type = sound(loop_type, fault)?.unwrap_or(RawLoopKind::Unknown);
        reader.skip(32).map_err(|error| malformed(&error))?;
        let count = usize::try_from(count)
            .ok()
            .filter(|count| *count <= reader.remaining() / 8)
            .ok_or_else(|| CodecError::malformed("invalid V1 boundary trim count"))?;
        if count == 0 {
            fault.get_or_insert_with(|| CodecError::malformed("V1 boundary has no trim"));
        }
        let index = next_index(self.brep.loops.len())?;
        let mut trims = Vec::new();
        for _ in 0..count {
            let trim = nested_chunk(self.data, &mut reader, TCODE_LEGACY_TRM)?;
            trims.push(next_index(self.brep.trims.len())?);
            self.trim(trim.body(), index, fault)?;
        }
        self.brep.loops.push(RawBrepLoop {
            index,
            trims,
            loop_type,
            face,
            source_range: stuff.range(),
        });
        Ok(index)
    }

    /// Reads a face up to its last trim. An error leaves the count of its trims open.
    fn face_record(&mut self, range: Range<usize>) -> Result<LegacyFace, CodecError> {
        let stuff = nested_stuff(self.data, range, TCODE_LEGACY_FAC, TCODE_LEGACY_FACSTUFF)?;
        let mut reader = BoundedReader::new(self.data, stuff.body().start, stuff.body().end)
            .map_err(|error| malformed(&error))?;
        let mut fault = None;
        let reversed_surface = reader.i32().map_err(|error| malformed(&error))?;
        if !matches!(reversed_surface, 0 | 1) {
            fault = Some(CodecError::malformed("invalid V1 face reversal"));
        }
        let _face_type = reader.i32().map_err(|error| malformed(&error))?;
        let boundary_flags = reader.i32().map_err(|error| malformed(&error))?;
        reader.skip(48).map_err(|error| malformed(&error))?;
        let seams = legacy_mates(&mut reader, "face seam")?;
        let surface = nested_chunk(self.data, &mut reader, TCODE_LEGACY_SRF)?;
        let surface = sound(
            legacy_surface(self.data, surface.body(), self.scale),
            &mut fault,
        )?;
        let boundary_count = usize::try_from(boundary_flags)
            .map(|flags| flags / 2)
            .ok()
            .filter(|count| *count <= reader.remaining() / 8)
            .ok_or_else(|| CodecError::malformed("invalid V1 face boundary count"))?;
        let index = next_index(self.brep.faces.len())?;
        let mut loops = Vec::new();
        for _ in 0..boundary_count {
            let boundary = nested_chunk(self.data, &mut reader, TCODE_LEGACY_BND)?;
            loops.push(self.boundary(boundary.body(), index, &mut fault)?);
        }
        Ok(LegacyFace {
            reversed_surface: reversed_surface == 1,
            seams,
            surface,
            loops,
            fault,
            source_range: stuff.range(),
        })
    }

    /// Adds a face whose loops start at `first_loop` and whose trims start at
    /// `first_trim`.
    fn place_face(
        &mut self,
        face: LegacyFace,
        first_loop: usize,
        first_trim: usize,
    ) -> Result<(), CodecError> {
        let LegacyFace {
            reversed_surface,
            seams,
            surface,
            mut loops,
            fault,
            source_range,
        } = face;
        let surface = match (fault, surface) {
            (None, Some(surface)) => surface,
            (fault, _) => {
                return Err(fault.unwrap_or_else(|| CodecError::malformed("V1 face has no surface")))
            }
        };
        let index = next_index(self.brep.faces.len())?;
        let mut outer = None;
        let mut inner = false;
        for (position, boundary) in self.brep.loops[first_loop..].iter().enumerate() {
            match boundary.loop_type {
                RawLoopKind::Outer if outer.replace(position).is_some() => {
                    return Err(CodecError::malformed(format_args!(
                        "V1 face {index} states more than one outer boundary"
                    )));
                }
                RawLoopKind::Inner => inner = true,
                _ => {}
            }
        }
        match outer {
            Some(outer) => loops[..=outer].rotate_right(1),
            None if inner => {
                return Err(CodecError::malformed(format_args!(
                    "V1 face {index} classifies its boundaries but states no outer boundary"
                )));
            }
            None => {}
        }
        let slots = (first_trim..self.brep.trims.len())
            .filter(|trim| self.brep.trims[*trim].trim_type == RawTrimKind::Seam)
            .map(|trim| PairedTrim {
                record: Some(trim),
                spare: None,
            })
            .collect();
        self.glue(RawTrimKind::Seam, slots, &[], &seams)?;
        self.brep.surfaces.push(Some(surface_carrier(surface)));
        self.brep.faces.push(RawBrepFace {
            index,
            loops,
            surface: index,
            reversed_surface,
            material_channel: 0,
            uuid: None,
            color: None,
            source_range,
        });
        Ok(())
    }

    /// Reads a face alone.
    fn face(&mut self, range: Range<usize>) -> Result<(), CodecError> {
        let face = self.face_record(range)?;
        self.place_face(face, 0, 0)
    }

    fn shell(&mut self, range: Range<usize>) -> Result<(), CodecError> {
        let stuff = child_with_type(self.data, range, TCODE_LEGACY_SHLSTUFF)?.ok_or_else(|| {
            CodecError::Malformed("V1 shell has no shell-stuff chunk".to_string())
        })?;
        let mut reader = BoundedReader::new(self.data, stuff.body().start, stuff.body().end)
            .map_err(|error| malformed(&error))?;
        let _outer = reader.i32().map_err(|error| malformed(&error))?;
        let face_count = usize::try_from(reader.i32().map_err(|error| malformed(&error))?)
            .ok()
            .filter(|count| *count > 0)
            .ok_or_else(|| CodecError::Malformed("invalid V1 shell face count".to_string()))?;
        reader.skip(48).map_err(|error| malformed(&error))?;
        let mates = legacy_mates(&mut reader, "shell glue")?;
        if face_count > reader.remaining() / 8 {
            return Err(CodecError::Malformed(
                "V1 shell face count exceeds the remaining bytes".to_string(),
            ));
        }
        let mut open_counts = Vec::new();
        for position in 0..face_count {
            let face = nested_chunk(self.data, &mut reader, TCODE_LEGACY_FAC)?;
            let first_curve = self.edge_curves.len();
            let first_trim = self.brep.trims.len();
            let first_loop = self.brep.loops.len();
            let first_mated = self.mated.len();
            let read = match self.face_record(face.body()) {
                Ok(face) => self.place_face(face, first_loop, first_trim),
                Err(error) => {
                    open_counts.push(self.mated.len());
                    Err(error)
                }
            };
            let code = RhinoLossCode::TopologyBrepFallback;
            let label = format!("face {position} of the V1 shell was given up");
            if self.warnings.optional(read, code, label)?.is_some() {
                continue;
            }
            for slot in first_mated..self.mated.len() {
                if let Some(record) = self.mated[slot].record.take() {
                    let edge = self.brep.trims.get(record).and_then(|trim| trim.edge);
                    self.mated[slot].spare = edge
                        .and_then(|edge| usize::try_from(edge).ok())
                        .and_then(|edge| self.take_edge_curve(edge));
                }
            }
            self.edge_curves.truncate(first_curve);
            self.brep.c3.truncate(first_curve);
            self.brep.c2.truncate(first_trim);
            self.brep.trims.truncate(first_trim);
            self.brep.loops.truncate(first_loop);
        }
        if self.brep.faces.is_empty() {
            return Err(CodecError::malformed("no face of the V1 shell was read"));
        }
        let mated = std::mem::take(&mut self.mated);
        self.glue(RawTrimKind::Mated, mated, &open_counts, &mates)
    }

    /// Gives both trims of each stored pair one edge. `open_counts` holds the
    /// position in `slots` of each face whose trims were not all counted. The
    /// list then places the slots before the first of them from its start and the
    /// slots after the last from its end.
    fn glue(
        &mut self,
        kind: RawTrimKind,
        mut slots: Vec<PairedTrim>,
        open_counts: &[usize],
        mates: &[usize],
    ) -> Result<(), CodecError> {
        let missing = match mates.len().checked_sub(slots.len()) {
            Some(missing) if missing == 0 || !open_counts.is_empty() => missing,
            _ => {
                self.warnings.push(format_args!(
                    "V1 Brep pairs {} {kind:?} trims and stores {}; no pair of them shares an edge",
                    mates.len(),
                    slots.len()
                ));
                return Ok(());
            }
        };
        let front = match open_counts.first() {
            Some(first) if missing > 0 => *first,
            _ => slots.len(),
        };
        let back = match open_counts.last() {
            Some(last) if missing > 0 => *last,
            _ => slots.len(),
        };
        let slot_of = |place: usize| match place.checked_sub(missing) {
            _ if place < front => Some(place),
            Some(slot) if (back..slots.len()).contains(&slot) => Some(slot),
            _ => None,
        };
        let pairs = mates
            .iter()
            .enumerate()
            .filter_map(|(place, mate)| Some((slot_of(place)?, slot_of(*mate)?)))
            .collect::<Vec<_>>();
        for (slot, mate) in pairs {
            let Some(record) = slots[slot].record else {
                continue;
            };
            let edge = self.brep.trims[record].edge;
            let Some(mate_record) = slots[mate].record else {
                if let (None, Some(spare)) = (edge, slots[mate].spare.take()) {
                    self.brep.trims[record].edge = Some(self.add_edge_curve(spare)?);
                }
                continue;
            };
            let edge = match (edge, self.brep.trims[mate_record].edge) {
                (Some(edge), None) | (None, Some(edge)) => Some(edge),
                _ => continue,
            };
            self.brep.trims[record].edge = edge;
            self.brep.trims[mate_record].edge = edge;
        }
        Ok(())
    }
}

/// The unit system of a V1 document, and its linear and angular tolerance.
fn v1_units(data: &[u8], chunk: &crate::chunks::Chunk) -> Result<(i32, [f64; 2]), CodecError> {
    let body = chunk.body();
    let read = || {
        let mut reader = BoundedReader::new(data, body.start, body.end)?;
        let version = reader.i32()?;
        if version != 1 {
            return Err(crate::chunks::FramingError::unsupported(
                body.start,
                format!("unsupported V1 unit structure {version}"),
            ));
        }
        let unit = reader.i32()?;
        let linear = reader.f64()?;
        let _relative_tolerance = reader.f64()?;
        Ok((unit, [linear, reader.f64()?]))
    };
    read().map_err(crate::container::framing_error)
}

fn legacy_mates(reader: &mut BoundedReader<'_>, label: &str) -> Result<Vec<usize>, CodecError> {
    let count = reader.checked_count(2, usize::MAX).map_err(|error| {
        CodecError::malformed(format_args!("invalid V1 {label} count: {error}"))
    })?;
    let mut mates = Vec::new();
    for _ in 0..count {
        mates.push(usize::from(
            reader.u16().map_err(|error| malformed(&error))?,
        ));
    }
    Ok(mates)
}

/// Reads the V1 shell or face record `chunk`, with the warnings of its reader.
fn legacy_brep(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    chunk: &crate::chunks::Chunk,
    scale: MillimeterScale,
) -> Result<(ValidatedRawBrep, Diagnostics), CodecError> {
    let mut reader = LegacyBrepReader {
        ctx,
        data,
        scale,
        brep: RawBrep::default(),
        edge_curves: Vec::new(),
        mated: Vec::new(),
        warnings: Diagnostics::new(),
    };
    if chunk.typecode == TCODE_LEGACY_FAC {
        reader.face(chunk.body())?;
    } else {
        reader.shell(chunk.body())?;
    }
    let LegacyBrepReader {
        mut brep,
        mut edge_curves,
        mut warnings,
        ..
    } = reader;
    crate::brep::legacy_topology(
        ctx,
        chunk.header_start,
        &mut edge_curves,
        &mut brep,
        &mut warnings,
    )
    .map_err(geometry_error)?;
    let brep = ValidatedRawBrep::try_new(brep).map_err(geometry_error)?;
    Ok((brep, warnings))
}

fn v1_association(record: &UnknownId) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new(record.as_str().to_owned())
            .ok_or_else(|| CodecError::malformed("V1 record identity is blank"))?,
    ))
}

/// The source object of a V1 record whose geometry stands alone.
fn v1_standalone(record: &UnknownId) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation {
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
        ..v1_association(record)?
    })
}

fn transfer_brep(
    expand: crate::mesh::MeshExpand<'_>,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::Annotations,
    brep: &ValidatedRawBrep,
    key: &str,
    record: &UnknownId,
) -> Result<Vec<LossNote>, CodecError> {
    let ctx = expand.ctx();
    let association = v1_association(record)?;
    let staged = crate::decode::stage_brep(crate::decode::BrepTransferInput {
        expand,
        data: expand.data(),
        archive: ArchiveVersion::V1,
        writer_version: None,
        brep,
        key,
        association: &association,
        display: &crate::decode::ObjectDisplay::default(),
        scale: MillimeterScale::IDENTITY,
        mesh_budget: &mut crate::mesh::MeshBudget::new(),
    })
    .map_err(geometry_error)?;
    let staged = crate::decode::admit_brep_draft(ctx, ir.tolerances, staged)?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(staged.draft.entity_count()),
        "Rhino V1 Brep topology",
    )?;
    staged
        .draft
        .commit(ir, annotations, ctx)?
        .map_err(CodecError::malformed)?;
    let mut losses = staged.typed_losses;
    losses.extend(brep.raw().losses.iter().cloned());
    losses.extend(diagnostic_losses(brep.warnings()));
    losses.extend(diagnostic_losses(&staged.warnings));
    Ok(losses)
}

fn diagnostic_losses(warnings: &Diagnostics) -> impl Iterator<Item = LossNote> + '_ {
    warnings.iter().map(|warning| {
        warning
            .code
            .unwrap_or(RhinoLossCode::ObjectDecodeDiagnostic)
            .note(format_args!("{}", warning.message))
    })
}

fn legacy_point(
    data: &[u8],
    range: std::ops::Range<usize>,
    scale: MillimeterScale,
) -> Result<FinitePoint3, CodecError> {
    let mut reader =
        BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))?;
    let mut coordinate = || {
        reader
            .f64()
            .map(|value| value * scale.value())
            .map_err(|error| malformed(&error))
    };
    FinitePoint3::new(Point3::new(coordinate()?, coordinate()?, coordinate()?))
        .ok_or_else(|| CodecError::malformed("V1 point is not finite"))
}

fn legacy_mesh(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    range: std::ops::Range<usize>,
    id: String,
    scale: MillimeterScale,
    diagnostics: &mut Vec<String>,
) -> Result<Tessellation, CodecError> {
    let geometry = child_with_type(data, range, TCODE_COMPRESSED_MESH_GEOMETRY)?
        .ok_or_else(|| CodecError::Malformed("V1 mesh has no compressed geometry".to_string()))?;
    let mut reader = BoundedReader::new(data, geometry.body().start, geometry.body().end)
        .map_err(|error| malformed(&error))?;
    let point_count = reader
        .checked_count(6, usize::MAX)
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(|| CodecError::Malformed("invalid V1 mesh point count".to_string()))?;
    let face_count = usize::try_from(reader.i32().map_err(|error| malformed(&error))?)
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(|| CodecError::Malformed("invalid V1 mesh face count".to_string()))?;
    let has_normals = reader.i32().map_err(|error| malformed(&error))? != 0;
    let has_uv = reader.i32().map_err(|error| malformed(&error))? != 0;
    let minimum = Point3::new(
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
    );
    let maximum = Point3::new(
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
        reader.f64().map_err(|error| malformed(&error))? * scale.value(),
    );
    let step = [
        (maximum.x - minimum.x) / 65535.0,
        (maximum.y - minimum.y) / 65535.0,
        (maximum.z - minimum.z) / 65535.0,
    ];
    let mut vertices = Vec::<Point3>::new();
    for _ in 0..point_count {
        let q = [
            reader.u16().map_err(|error| malformed(&error))?,
            reader.u16().map_err(|error| malformed(&error))?,
            reader.u16().map_err(|error| malformed(&error))?,
        ];
        vertices.push(Point3::new(
            minimum.x + step[0] * f64::from(q[0]),
            minimum.y + step[1] * f64::from(q[1]),
            minimum.z + step[2] * f64::from(q[2]),
        ));
    }
    let mut faces = Vec::<[u32; 4]>::new();
    for _ in 0..face_count {
        let face = if point_count < 65535 {
            [
                u32::from(reader.u16().map_err(|error| malformed(&error))?),
                u32::from(reader.u16().map_err(|error| malformed(&error))?),
                u32::from(reader.u16().map_err(|error| malformed(&error))?),
                u32::from(reader.u16().map_err(|error| malformed(&error))?),
            ]
        } else {
            [
                reader.u32().map_err(|error| malformed(&error))?,
                reader.u32().map_err(|error| malformed(&error))?,
                reader.u32().map_err(|error| malformed(&error))?,
                reader.u32().map_err(|error| malformed(&error))?,
            ]
        };
        if face
            .iter()
            .any(|index| usize::try_from(*index).map_or(true, |index| index >= point_count))
        {
            return Err(CodecError::Malformed(
                "V1 mesh face index is out of range".to_string(),
            ));
        }
        faces.push(face);
    }
    let mut normals = if has_normals {
        Some(Vec::<Vector3>::new())
    } else {
        None
    };
    if let Some(normals) = normals.as_mut() {
        for _ in 0..point_count {
            normals.push(Vector3::new(
                f64::from(
                    reader
                        .u8()
                        .map_err(|error| malformed(&error))?
                        .cast_signed(),
                ) / 127.0,
                f64::from(
                    reader
                        .u8()
                        .map_err(|error| malformed(&error))?
                        .cast_signed(),
                ) / 127.0,
                f64::from(
                    reader
                        .u8()
                        .map_err(|error| malformed(&error))?
                        .cast_signed(),
                ) / 127.0,
            ));
        }
    }
    let mut channels = Vec::new();
    if has_uv {
        let mut uv = Vec::<u8>::new();
        for _ in 0..point_count {
            for _ in 0..2 {
                let quantized = reader.u16().map_err(|error| malformed(&error))?;
                let coordinate =
                    cadmpeg_core::convert::f32_from_f64(f64::from(quantized) / 65535.0)
                        .ok_or_else(|| CodecError::malformed("V1 mesh UV is not finite"))?;
                uv.extend(coordinate.to_le_bytes());
            }
        }
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(uv.len()),
            "Rhino mesh raw channel",
        )?;
        channels
            .push(crate::mesh::channel(crate::mesh::CHANNEL_UV, 8, uv).map_err(geometry_error)?);
    }
    let (triangles, dropped_faces) =
        crate::mesh::triangulate_faces(&faces, &vertices, |point| point).map_err(geometry_error)?;
    if dropped_faces != 0 {
        diagnostics.push(format!(
            "{dropped_faces} degenerate V1 mesh face(s) with fewer than three distinct vertices dropped"
        ));
    }
    Tessellation::new(
        cadmpeg_ir::ids::TessellationId::mint(id)
            .map_err(|error| CodecError::Malformed(error.to_string()))?,
        cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(vertices, triangles, normals)?,
        channels,
    )
    .map_err(|err| CodecError::Malformed(err.to_string()))
}

fn push_composite_wire_curve(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::Annotations,
    key: &str,
    record: &UnknownId,
    (segments, ends, contiguous): (Vec<NurbsCurve>, &[[FinitePoint3; 2]], &[bool]),
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::{
        CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition,
    };

    let entity_count = segments
        .len()
        .checked_add(9)
        .ok_or_else(|| CodecError::malformed("V1 composite curve entity count overflow"))?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(entity_count),
        "Rhino V1 composite curve topology",
    )?;
    let count_u32 = u32::try_from(segments.len())
        .map_err(|_| CodecError::Malformed("V1 composite curve count overflow".to_string()))?;
    let end_param = FiniteReal::new(f64::from(count_u32))
        .ok_or_else(|| CodecError::Malformed("V1 composite curve domain overflow".to_string()))?;
    let parameter_range =
        cadmpeg_ir::scalar::IncreasingParameterInterval::between(FiniteReal::ZERO, end_param);
    let body = legacy_identity_key(format!("curve-{key}"))?;
    let curve_key = legacy_identity_key(key)?;
    let mut composite_segments = Vec::new();
    for (index, segment) in segments.into_iter().enumerate() {
        let child_key = legacy_identity_key(format!("{key}.component-{index}"))?;
        let child_id = cadmpeg_ir::ids::CurveId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "curve"),
            child_key,
        );
        ir.geometry.curves.push(Curve::new(
            child_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(segment)),
        ));
        let transition =
            if index.checked_sub(1).and_then(|prev| contiguous.get(prev)) == Some(&true) {
                CompositeCurveTransition::Continuous
            } else {
                CompositeCurveTransition::Discontinuous
            };
        composite_segments.push(CompositeCurveSegment {
            curve: child_id,
            same_sense: true,
            transition,
        });
    }
    let segments = CompositeCurveSegments::try_from(composite_segments)
        .map_err(|error| CodecError::Malformed(error.to_string()))?;
    let id = cadmpeg_ir::ids::CurveId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "curve"),
        curve_key.clone(),
    );
    let association = v1_standalone(record)?;
    ir.geometry.curves.push(Curve {
        parameter_range,
        source_object: Some(association.clone()),
        ..Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments,
                self_intersect: None,
            }),
        )
    });
    let first = ends
        .first()
        .ok_or_else(|| CodecError::malformed("V1 composite curve has no segments"))?;
    let last = ends
        .last()
        .ok_or_else(|| CodecError::malformed("V1 composite curve has no segments"))?;
    let wire_ends = [first[0], last[1]];
    let wire = Wire {
        curve: id,
        ends: wire_ends,
        key: &curve_key,
        ids: object_body_ids(&body),
        association: Some(&association),
        display: ObjectDisplay::default(),
    };
    push_wire_body(ir, annotations, wire)?;
    Ok(())
}

fn push_wire_curve(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::Annotations,
    key: &str,
    record: &UnknownId,
    (curve, ends): (NurbsCurve, [FinitePoint3; 2]),
) -> Result<(), CodecError> {
    ctx.charge_entities(9, "Rhino V1 curve topology")?;
    let body = legacy_identity_key(format!("curve-{key}"))?;
    let key = legacy_identity_key(key)?;
    let id = cadmpeg_ir::ids::CurveId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "curve"),
        key.clone(),
    );
    let association = v1_standalone(record)?;
    ir.geometry.curves.push(Curve {
        source_object: Some(association.clone()),
        ..Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        )
    });
    let wire = Wire {
        curve: id,
        ends,
        key: &key,
        ids: object_body_ids(&body),
        association: Some(&association),
        display: ObjectDisplay::default(),
    };
    push_wire_body(ir, annotations, wire)?;
    Ok(())
}

fn transfer_direct(
    expand: crate::mesh::MeshExpand<'_>,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::Annotations,
    chunk: &crate::chunks::Chunk,
    record: &V1DirectRecord,
    key: &str,
    scale: MillimeterScale,
) -> Result<Vec<LossNote>, CodecError> {
    let ctx = expand.ctx();
    let offset = chunk.header_start;
    match &record.payload {
        V1DirectPayload::Annotation(payload) => annotations::transfer(
            ctx,
            ir,
            annotations,
            chunk,
            (&record.id, &v1_record_key(chunk)),
            payload,
            scale,
        ),
        V1DirectPayload::NurbsCurve(curve) => {
            let curve = preclass::curve(curve, scale, offset).map_err(geometry_error)?;
            let ends = curve_ends(ctx, &curve)?;
            let record = v1_record_id(chunk);
            push_wire_curve(ctx, ir, annotations, key, &record, (curve, ends))?;
            Ok(Vec::new())
        }
        V1DirectPayload::NurbsSurface(surface) => {
            let surface = preclass::surface(surface, scale, offset).map_err(geometry_error)?;
            ctx.charge_entities(1, "Rhino V1 surface")?;
            ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
                source_object: Some(v1_standalone(&v1_record_id(chunk))?),
                ..cadmpeg_ir::geometry::Surface::new(
                    cadmpeg_ir::ids::SurfaceId::compose(
                        &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
                        legacy_identity_key(key)?,
                    ),
                    TypedSurface::Nurbs(surface).into_geometry(),
                )
            });
            Ok(Vec::new())
        }
        V1DirectPayload::NurbsBrep(brep) => {
            let brep = preclass::brep(brep, chunk, scale).map_err(geometry_error)?;
            transfer_brep(expand, ir, annotations, &brep, key, &v1_record_id(chunk))
        }
        V1DirectPayload::Document(_) => Ok(Vec::new()),
    }
}

pub(crate) fn decode_v1(
    expand: crate::mesh::MeshExpand<'_>,
    token: NativeToken,
) -> Result<Decoded, CodecError> {
    let ctx = expand.ctx();
    let data = expand.data();
    let header = parse_header(data).map_err(framing_error)?;
    if header.archive_version != ArchiveVersion::V1 {
        return Err(CodecError::Malformed(
            "legacy decoder requires V1".to_string(),
        ));
    }
    let mut offset = header
        .start_offset
        .checked_add(file_header::LEN)
        .ok_or_else(|| CodecError::malformed("V1 archive header offset overflow"))?;
    let comment = chunk_at(data, offset, data.len(), ArchiveVersion::V1, false)
        .map_err(|error| malformed(&error))?;
    let comment_missing = comment.typecode != TCODE_COMMENT;
    if !comment_missing {
        require_long(&comment, TCODE_COMMENT).map_err(|error| malformed(&error))?;
        offset = comment.next_offset();
    }

    let primary = ArchiveVersion::V1.classify(None);

    let mut ir = CadIr::decoded(crate::container::source_meta(
        primary,
        crate::container::SourceMetaDetail::FlatLegacyArchive,
    )?);
    let mut decoded = 0_usize;
    let mut decoded_curves = 0_usize;
    let mut decoded_meshes = 0_usize;
    let mut decoded_breps = 0_usize;
    let mut decoded_annotations = 0_usize;
    let mut decoded_nurbs_curves = 0_usize;
    let mut decoded_nurbs_surfaces = 0_usize;
    let mut decoded_nurbs_breps = 0_usize;
    let mut decoded_document_records = 0_usize;
    let mut layer_count = 0_i64;
    let mut items_on_layer = BTreeMap::<i64, Vec<PresentationItem>>::new();
    let mut omitted = BTreeMap::<u32, usize>::new();
    let mut direct_records = Vec::new();
    let mut records = V1Records {
        ctx,
        data,
        retention: SourceRetention::new(),
        typed: Vec::new(),
        opaque: Vec::new(),
        given_up: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut has_unit_record = false;
    let mut unit_losses = Vec::new();
    let mut brep_losses = Vec::new();
    let mut curve_losses = Vec::new();
    let mut direct_losses = Vec::new();
    let mut annotations = cadmpeg_ir::Annotations::default();
    let mut scale = MillimeterScale::IDENTITY;
    let bump_usize = |counter: &mut usize| -> Result<(), CodecError> {
        *counter = counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("V1 record counter overflow"))?;
        Ok(())
    };
    while offset < data.len() {
        let chunk = chunk_at(data, offset, data.len(), ArchiveVersion::V1, false)
            .map_err(|error| malformed(&error))?;
        if chunk.typecode == TCODE_ENDOFFILE {
            break;
        }
        if chunk.typecode == TCODE_ENDOFTABLE {
            offset = chunk.next_offset();
            continue;
        }
        let first_body = ir.geometry.bodies.len();
        let first_mesh = ir.model.tessellations.len();
        if chunk.typecode == TCODE_UNIT_AND_TOLERANCES && !chunk.short() {
            if has_unit_record {
                unit_losses.push(RhinoLossCode::DuplicateRecordResolved.note(format_args!(
                    "V1 document has multiple unit records; record at offset {offset} wins"
                )));
            }
            has_unit_record = true;
            match v1_units(data, &chunk) {
                Ok((unit, [linear, angular])) => {
                    if let Some(unit) = crate::settings::StandardUnit::from_value(unit) {
                        scale = unit.into();
                    } else {
                        unit_losses.push(RhinoLossCode::GeometryLengthUnitAssumed.note(
                            format_args!(
                                "the V1 document stores unit system {unit}; length values are read as millimetres"
                            ),
                        ));
                    }
                    let linear = linear * scale.value();
                    ir.tolerances.linear = crate::decode::admitted_tolerance(
                        cadmpeg_ir::scalar::PositiveLength::new(linear),
                        linear,
                        CadIr::empty().tolerances.linear,
                        "linear",
                        &mut unit_losses,
                    );
                    ir.tolerances.angular = crate::decode::admitted_tolerance(
                        cadmpeg_ir::scalar::PositiveAngle::new(angular),
                        angular,
                        CadIr::empty().tolerances.angular,
                        "angular",
                        &mut unit_losses,
                    );
                }
                Err(error) => {
                    unit_losses.push(RhinoLossCode::GeometryLengthUnitAssumed.note(
                        "the unit record of the V1 document does not read; length values are read as millimetres",
                    ));
                    records.refuse(&chunk, "unit record", error)?;
                }
            }
        } else if document::is_document_record(chunk.typecode) {
            match document::decode(data, &chunk, layer_count, &mut unit_losses) {
                Ok(payload) => {
                    ctx.charge_entities(1, "Rhino V1 document record")?;
                    direct_records.push(V1DirectRecord::new(
                        &chunk,
                        scale,
                        V1DirectPayload::Document(Box::new(payload)),
                    ));
                    records.keep_typed(&chunk)?;
                    bump_usize(&mut decoded_document_records)?;
                }
                Err(error) => records.refuse(&chunk, "document record", error)?,
            }
            // An unreadable layer keeps its index, so later layers keep theirs.
            layer_count = layer_count
                .checked_add(i64::from(chunk.typecode == document::LAYER))
                .ok_or_else(|| CodecError::malformed("V1 layer counter overflow"))?;
        } else if chunk.typecode == TCODE_RH_POINT && !chunk.short() {
            let position = match legacy_point(data, chunk.body(), scale) {
                Ok(position) => position,
                Err(error) => {
                    records.refuse(&chunk, "point", error)?;
                    offset = chunk.next_offset();
                    continue;
                }
            };
            ctx.charge_entities(5, "Rhino V1 point topology")?;

            let key = legacy_identity_key(format!("legacy-{decoded:06}"))?;
            let vertex_id = cadmpeg_ir::ids::VertexId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                key.clone(),
            );
            let point_id = cadmpeg_ir::ids::PointId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                key.clone(),
            );
            ir.geometry
                .points
                .push(Point::new(point_id.clone(), position, None));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex_id.clone(), point_id));
            push_point_body(
                &mut ir.geometry,
                &mut annotations,
                object_body_ids(&key),
                vec![vertex_id],
                ObjectDisplay::default(),
            );
            records.keep_typed(&chunk)?;
            bump_usize(&mut decoded)?;
        } else if matches!(
            chunk.typecode,
            TCODE_TEXT_BLOCK
                | TCODE_ANNOTATION_LEADER
                | TCODE_LINEAR_DIMENSION
                | TCODE_ANGULAR_DIMENSION
                | TCODE_RADIAL_DIMENSION
                | TCODE_RHINOIO_OBJECT_NURBS_CURVE
                | TCODE_RHINOIO_OBJECT_NURBS_SURFACE
                | TCODE_RHINOIO_OBJECT_BREP
        ) && !chunk.short()
        {
            match ctx.run_part(|| v1_direct_record(data, &chunk, scale))? {
                Ok(record) => {
                    ctx.charge_entities(1, "Rhino V1 direct record")?;
                    match ctx.run_part(|| {
                        transfer_direct(
                            expand,
                            &mut ir,
                            &mut annotations,
                            &chunk,
                            &record,
                            &format!("legacy-direct-{:06}", direct_records.len()),
                            scale,
                        )
                    })? {
                        Ok(mut losses) => {
                            direct_losses.append(&mut losses);
                        }
                        Err(error) => {
                            direct_losses.push(RhinoLossCode::ObjectFamilyNotTransferred.note(
                                format_args!(
                                    "V1 record {} is kept in native form only: {error}",
                                    record.id
                                ),
                            ));
                        }
                    }

                    if matches!(
                        chunk.typecode,
                        TCODE_TEXT_BLOCK
                            | TCODE_ANNOTATION_LEADER
                            | TCODE_LINEAR_DIMENSION
                            | TCODE_ANGULAR_DIMENSION
                            | TCODE_RADIAL_DIMENSION
                    ) {
                        bump_usize(&mut decoded_annotations)?;
                    } else if chunk.typecode == TCODE_RHINOIO_OBJECT_NURBS_CURVE {
                        bump_usize(&mut decoded_nurbs_curves)?;
                    } else if chunk.typecode == TCODE_RHINOIO_OBJECT_NURBS_SURFACE {
                        bump_usize(&mut decoded_nurbs_surfaces)?;
                    } else {
                        bump_usize(&mut decoded_nurbs_breps)?;
                    }
                    direct_records.push(record);
                    records.keep_typed(&chunk)?;
                }
                Err(error) => records.refuse_part(&chunk, "direct record", &error)?,
            }
        } else if chunk.typecode == TCODE_LEGACY_CRV && !chunk.short() {
            let decoded_curve = ctx.run_part(|| {
                legacy_curve_segments(data, chunk.body().clone(), scale).and_then(|segments| {
                    let ends = segments
                        .iter()
                        .map(|segment| curve_ends(ctx, segment))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((segments, ends))
                })
            })?;
            match decoded_curve {
                Ok((mut segments, ends)) => {
                    let key = format!("legacy-{decoded_curves:06}");
                    if segments.len() == 1 {
                        if let Some(curve) = segments.pop() {
                            push_wire_curve(
                                ctx,
                                &mut ir,
                                &mut annotations,
                                &key,
                                &v1_record_id(&chunk),
                                (curve, ends[0]),
                            )?;
                        }
                    } else {
                        let file_unit = |point: FinitePoint3| {
                            let point = point.get();
                            Point3::new(
                                point.x / scale.value(),
                                point.y / scale.value(),
                                point.z / scale.value(),
                            )
                        };
                        let contiguous = ends
                            .windows(2)
                            .map(|pair| {
                                crate::curves::points_coincident(
                                    file_unit(pair[0][1]),
                                    file_unit(pair[1][0]),
                                )
                            })
                            .collect::<Vec<_>>();
                        let can_join = segments.iter().all(|segment| !segment.periodic())
                            && contiguous.iter().all(|meeting| *meeting);
                        let joined = if can_join {
                            ctx.run_part(|| legacy_curve(data, chunk.body().clone(), scale))?
                                .ok()
                        } else {
                            None
                        };
                        if let Some(joined) = joined {
                            curve_losses.extend(diagnostic_losses(&joined.warnings));
                            let ends = curve_ends(ctx, &joined.curve)?;
                            push_wire_curve(
                                ctx,
                                &mut ir,
                                &mut annotations,
                                &key,
                                &v1_record_id(&chunk),
                                (joined.curve, ends),
                            )?;
                        } else {
                            push_composite_wire_curve(
                                ctx,
                                &mut ir,
                                &mut annotations,
                                &key,
                                &v1_record_id(&chunk),
                                (segments, &ends, &contiguous),
                            )?;
                        }
                    }
                    bump_usize(&mut decoded_curves)?;
                    records.keep_typed(&chunk)?;
                }
                Err(error) => records.refuse_part(&chunk, "curve", &error)?,
            }
        } else if matches!(chunk.typecode, TCODE_LEGACY_FAC | TCODE_LEGACY_SHL) && !chunk.short() {
            let transferred = ctx.run_part(|| {
                legacy_brep(ctx, data, &chunk, scale).and_then(|(brep, warnings)| {
                    let losses = transfer_brep(
                        expand,
                        &mut ir,
                        &mut annotations,
                        &brep,
                        &format!("legacy-brep-{decoded_breps:06}"),
                        &v1_record_id(&chunk),
                    )?;
                    Ok(diagnostic_losses(&warnings)
                        .chain(losses)
                        .collect::<Vec<_>>())
                })
            })?;
            match transferred {
                Ok(mut losses) => {
                    brep_losses.append(&mut losses);
                    records.keep_typed(&chunk)?;
                    bump_usize(&mut decoded_breps)?;
                }
                Err(error) => records.refuse_part(&chunk, "Brep", &error)?,
            }
        } else if chunk.typecode == TCODE_MESH_OBJECT && !chunk.short() {
            match ctx.run_part(|| {
                legacy_mesh(
                    ctx,
                    data,
                    chunk.body().clone(),
                    format!("rhino:object:tessellation#legacy-{decoded_meshes:06}"),
                    scale,
                    &mut records.diagnostics,
                )
            })? {
                Ok(mesh) => {
                    ctx.charge_entities(1, "Rhino V1 mesh")?;

                    ir.model.tessellations.push(mesh.with_of(
                        cadmpeg_ir::tessellation::Meshed::definition(
                            crate::product::root_definition_id(),
                        ),
                    ));
                    records.keep_typed(&chunk)?;
                    bump_usize(&mut decoded_meshes)?;
                }
                Err(error) => records.refuse_part(&chunk, "mesh", &error)?,
            }
        } else {
            count_v1_omission(&mut omitted, chunk.typecode)?;
            records.keep_opaque(&chunk)?;
        }
        let bodies = ir.geometry.bodies[first_body..].iter();
        let meshes = ir.model.tessellations[first_mesh..].iter();
        let items = bodies
            .map(|body| PresentationItem::Body {
                body: body.id.clone(),
            })
            .chain(meshes.map(|mesh| PresentationItem::Tessellation {
                tessellation: mesh.id.clone(),
            }))
            .collect::<Vec<_>>();
        if !items.is_empty() {
            match document::layer_reference(data, &chunk, &mut unit_losses) {
                Ok(Some(layer)) => items_on_layer.entry(layer).or_default().extend(items),
                Ok(None) => {}
                Err(error) => records
                    .diagnostics
                    .push(format!("V1 object attributes at offset {offset}: {error}")),
            }
        }
        offset = chunk.next_offset();
    }
    if !has_unit_record {
        unit_losses.push(
            RhinoLossCode::GeometryLengthUnitAssumed
                .note("the V1 document has no unit record; length values are read as millimetres"),
        );
    }
    ir.model.presentation_layers =
        document::presentation_layers(ctx, &direct_records, items_on_layer)?;
    if !direct_records.is_empty() {
        let namespace = ir.native.own_mut(token);
        namespace
            .set_arena(ctx, "legacy_v1_records", &direct_records)
            .map_err(CodecError::malformed)?;
    }
    ir.state_root_definition(
        ctx,
        crate::product::root_definition_id(),
        cadmpeg_ir::ExternalDocument::default(),
    )?;
    ir.finalize();
    let opaque_count = records.opaque.len();
    let opaque_bytes = records
        .opaque
        .iter()
        .filter(|record| record.data().is_some())
        .count();
    let typed_source_count = records.typed.len();
    let typed_source_bytes = records
        .typed
        .iter()
        .filter(|record| record.data().is_some())
        .count();
    let mut losses = Vec::new();
    if comment_missing {
        losses.push(
            RhinoLossCode::ContainerScanDiagnostic
                .note(format_args!("V1 archive has no leading comment chunk")),
        );
    }
    for (typecode, count) in omitted {
        losses.push(match document::untyped_settings(typecode) {
            Some(settings) => RhinoLossCode::SettingsRecordNotTyped.note(format_args!(
                "V1 {settings} settings (typecode {typecode:#010x}): {count} records retained \
                 without a typed reading"
            )),
            None => RhinoLossCode::ObjectFamilyNotTransferred.note(format_args!(
                "V1 typecode {typecode:#010x}: {count} records not transferred"
            )),
        });
    }
    losses.append(&mut unit_losses);
    losses.append(&mut brep_losses);
    losses.append(&mut curve_losses);
    losses.append(&mut direct_losses);
    let mut notes = Vec::new();
    notes.push(format!("decoded {decoded} V1 point records, {decoded_curves} curves, {decoded_meshes} meshes, and {decoded_breps} Breps"));
    if !direct_records.is_empty() {
        notes.push(format!("typed {decoded_annotations} V1 annotations, {decoded_nurbs_curves} pre-class NURBS curves, {decoded_nurbs_surfaces} pre-class NURBS surfaces, {decoded_nurbs_breps} pre-class NURBS Breps, and {decoded_document_records} document records"));
    }
    if opaque_count > 0 {
        notes.push(format!("retained metadata/digests for {opaque_count} unsupported V1 records; complete bytes for {opaque_bytes}"));
    }
    if typed_source_count > 0 {
        notes.push(format!("retained complete source boundaries/digests for {typed_source_count} typed V1 records; complete bytes for {typed_source_bytes}"));
    }

    notes.extend(records.diagnostics);
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    for (key, count) in [
        (crate::coverage::LEGACY_V1_POINTS, decoded),
        (crate::coverage::LEGACY_V1_CURVES, decoded_curves),
        (crate::coverage::LEGACY_V1_MESHES, decoded_meshes),
        (crate::coverage::LEGACY_V1_BREPS, decoded_breps),
        (crate::coverage::LEGACY_V1_ANNOTATIONS, decoded_annotations),
        (
            crate::coverage::LEGACY_V1_NURBS_CURVES,
            decoded_nurbs_curves,
        ),
        (
            crate::coverage::LEGACY_V1_NURBS_SURFACES,
            decoded_nurbs_surfaces,
        ),
        (crate::coverage::LEGACY_V1_NURBS_BREPS, decoded_nurbs_breps),
    ] {
        coverage.record(key, count);
    }
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(data));
    source_fidelity.annotations = annotations;
    source_fidelity.retain_unknown_records(
        "",
        records
            .opaque
            .into_iter()
            .map(|record| record.with_untyped([cadmpeg_core::decode::ArenaClass::Model]))
            .chain(records.typed),
    )?;
    crate::container::commit_given_up(
        ctx,
        data,
        &mut ir,
        &mut source_fidelity,
        records.given_up,
        &mut losses,
    )?;
    let transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        ir.has_transferred_geometry(),
    );
    Ok(Decoded {
        ir,
        body: {
            let mut body = DecodeBody::new(transfer);
            body.coverage = coverage;
            body.losses = losses;
            body.notes = notes;
            body
        },
        source_fidelity,
    })
}

fn v1_nurbs_object<T>(
    data: &[u8],
    range: std::ops::Range<usize>,
    decode: impl FnOnce(&[u8], std::ops::Range<usize>) -> Result<T, CodecError>,
) -> Result<T, CodecError> {
    let mut reader =
        BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))?;
    let data_chunk = nested_chunk(data, &mut reader, TCODE_RHINOIO_OBJECT_DATA)?;
    let value = decode(data, data_chunk.body())?;
    reader.skip_remaining().map_err(|error| malformed(&error))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    mod brep_topology;

    use super::{
        TCODE_ANGULAR_DIMENSION, TCODE_ANNOTATION_LEADER, TCODE_COMMENT,
        TCODE_COMPRESSED_MESH_GEOMETRY, TCODE_ENDOFFILE, TCODE_ENDOFTABLE, TCODE_LEGACY_BND,
        TCODE_LEGACY_BNDSTUFF, TCODE_LEGACY_CRV, TCODE_LEGACY_CRVSTUFF, TCODE_LEGACY_FAC,
        TCODE_LEGACY_FACSTUFF, TCODE_LEGACY_SPL, TCODE_LEGACY_SPLSTUFF, TCODE_LEGACY_SRF,
        TCODE_LEGACY_SRFSTUFF, TCODE_LEGACY_TRM, TCODE_LEGACY_TRMSTUFF, TCODE_LINEAR_DIMENSION,
        TCODE_MESH_OBJECT, TCODE_RADIAL_DIMENSION, TCODE_RHINOIO_OBJECT_BREP,
        TCODE_RHINOIO_OBJECT_DATA, TCODE_RHINOIO_OBJECT_NURBS_CURVE,
        TCODE_RHINOIO_OBJECT_NURBS_SURFACE, TCODE_RH_POINT, TCODE_TEXT_BLOCK,
        TCODE_UNIT_AND_TOLERANCES,
    };
    use crate::chunks::{chunk_at, ArchiveVersion};
    use crate::loss::RhinoLossCode;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::unknown::part::Cause;
    use cadmpeg_test_support::{wire, EditableDecodeResult};

    pub(super) fn decode_v1(
        data: &[u8],
    ) -> Result<cadmpeg_ir::codec::Decoded, cadmpeg_core::CodecError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            data,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )?;
        super::decode_v1(
            crate::mesh::MeshExpand::new(&ctx, root),
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        )
    }

    fn v1_nurbs_curve_data(
        data: &[u8],
        range: std::ops::Range<usize>,
    ) -> Result<super::V1NurbsCurve, cadmpeg_core::CodecError> {
        super::v1_nurbs_curve_data(data, range)
    }

    fn v1_nurbs_surface_data(
        data: &[u8],
        range: std::ops::Range<usize>,
    ) -> Result<super::V1NurbsSurface, cadmpeg_core::CodecError> {
        super::v1_nurbs_surface_data(data, range)
    }

    #[test]
    fn v1_entity_limit_refusals_before_topology_creation() {
        type Case = (&'static str, Vec<u8>, u64, fn(&cadmpeg_ir::CadIr) -> usize);
        let mut curve_data = archive(&[]);
        curve_data.extend(legacy_line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3));
        let cases: [Case; 3] = [
            (
                "v1_point_refuses_entity_limit_before_topology_creation",
                archive(&[[1.0, 2.0, 3.0]]),
                4,
                |ir| ir.geometry.bodies.len(),
            ),
            (
                "v1_curve_refuses_entity_limit_before_topology_creation",
                curve_data,
                8,
                |ir| ir.geometry.curves.len(),
            ),
            (
                "v1_brep_refuses_entity_limit_before_topology_creation",
                legacy_face_archive(),
                1,
                |ir| ir.geometry.bodies.len(),
            ),
        ];
        for (case, data, max_entities, count) in cases {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_entities = max_entities;
            let (ctx, root) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&data, &arena, &policy)
                    .unwrap_or_else(|e| panic!("{case}: input fits service input limit: {e:?}"));
            let refusal = super::decode_v1(
                crate::mesh::MeshExpand::new(&ctx, root),
                cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            )
            .expect_err(case);
            assert!(
                matches!(
                    refusal,
                    cadmpeg_core::CodecError::ResourceLimit(limit)
                        if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                ),
                "{case}: expected Entities refusal, got {refusal:?}"
            );
            let decoded = decode_v1(&data)
                .unwrap_or_else(|e| panic!("{case}: decode the version 1 archive: {e:?}"));
            assert_eq!(count(&decoded.ir), 1, "{case}");
        }
    }

    fn rational_line(form: u8, poles: [([f64; 3], f64); 2]) -> Vec<u8> {
        rational_spline(form, &[0.0, 1.0], &poles)
    }

    fn rational_spline(form: u8, knots: &[f64], poles: &[([f64; 3], f64)]) -> Vec<u8> {
        let order = knots.len() + 2 - poles.len();
        let mut body = vec![3, form, u8::try_from(order).expect("fixture value fits u8")];
        body.extend(
            u16::try_from(poles.len())
                .expect("fixture value fits u16")
                .to_le_bytes(),
        );
        body.extend([0, 0]);
        body.extend([0_u8; 48]);
        if order > 2 {
            body.push(0);
        }
        for knot in knots {
            body.extend(knot.to_le_bytes());
        }
        for (point, weight) in poles {
            for value in point.iter().chain([weight]) {
                body.extend(value.to_le_bytes());
            }
        }
        body
    }

    #[test]
    fn v1_rational_spline_keeps_admitted_weights_and_refuses_zero() {
        for (weight, valid) in [(2.0, true), (0.0, false)] {
            let data = rational_line(1, [([0.0; 3], weight), ([1.0, 0.0, 0.0], 1.0)]);
            let result =
                super::legacy_spline(&data, 0..data.len(), super::MillimeterScale::IDENTITY);
            if valid {
                assert_eq!(
                    result
                        .expect("rational spline")
                        .weights()
                        .map(|weights| weights[0].get()),
                    Some(weight)
                );
            } else {
                assert!(matches!(
                    result,
                    Err(cadmpeg_core::CodecError::Malformed(message))
                        if message == "invalid V1 spline weight"
                ));
            }
        }
    }

    #[test]
    fn v1_rational_spline_stores_positions_in_each_rational_form() {
        for form in [1, 2] {
            let data = rational_line(form, [([0.0; 3], 1.0), ([4.0, 2.0, 6.0], 2.0)]);
            let spline =
                super::legacy_spline(&data, 0..data.len(), super::MillimeterScale::IDENTITY)
                    .expect("rational spline");
            assert_eq!(
                spline.control_points()[1].get(),
                Point3::new(4.0, 2.0, 6.0),
                "form {form}"
            );
        }
    }

    #[test]
    fn v1_rational_surface_keeps_admitted_weights_and_poles() {
        let surface = |first_weight: f64| {
            let mut stuff = vec![3, 0, 1, 1];
            stuff.extend(1_u16.to_le_bytes());
            stuff.extend(1_u16.to_le_bytes());
            stuff.extend([1, 0, 0, 0, 0, 0]);
            stuff.extend([0_u8; 48]);
            for _ in 0..2 {
                stuff.extend(0.0_f64.to_le_bytes());
                stuff.extend(1.0_f64.to_le_bytes());
            }
            for (index, point) in [
                [0.0_f64, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ]
            .into_iter()
            .enumerate()
            {
                for coordinate in point {
                    stuff.extend(coordinate.to_le_bytes());
                }
                stuff.extend((if index == 0 { first_weight } else { 1.0 }).to_le_bytes());
            }
            legacy_chunk(
                TCODE_LEGACY_SRF,
                &legacy_chunk(TCODE_LEGACY_SRFSTUFF, &stuff),
            )
        };
        for (weight, valid) in [(2.0, true), (0.0, false)] {
            let data = surface(weight);
            let wrapper = chunk_at(&data, 0, data.len(), ArchiveVersion::V1, false)
                .expect("V1 rational surface wrapper");
            let result =
                super::legacy_surface(&data, wrapper.body(), super::MillimeterScale::IDENTITY);
            if valid {
                let decoded = result.expect("rational surface");
                assert_eq!(decoded.weights().map(|rows| rows[0][0].get()), Some(weight));
                assert_eq!(decoded.pole_grid().u_count(), 2);
            } else {
                assert!(matches!(
                    result,
                    Err(cadmpeg_core::CodecError::Malformed(message))
                        if message == "invalid V1 surface weight"
                ));
            }
        }
    }

    #[test]
    fn v1_nurbs_knot_counts_refuse_i32_addition_overflow() {
        let words = [100_i32, 3, 0, 2, i32::MAX, 0];
        let curve = words
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(matches!(
            v1_nurbs_curve_data(&curve, 0..curve.len()),
            Err(cadmpeg_core::CodecError::Malformed(ref message))
                if message.contains("knot count overflow")
        ));

        let words = [100_i32, 3, 0, 2, 2, i32::MAX, 2, 0];
        let surface = words
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(matches!(
            v1_nurbs_surface_data(&surface, 0..surface.len()),
            Err(cadmpeg_core::CodecError::Malformed(ref message))
                if message.contains("knot count overflow")
        ));
    }

    pub(super) fn chunk(typecode: u32, body: &[u8]) -> Vec<u8> {
        let mut bytes = typecode.to_le_bytes().to_vec();
        bytes.extend((i32::try_from(body.len()).expect("fixture value fits i32")).to_le_bytes());
        bytes.extend(body);
        bytes
    }

    pub(super) fn short(typecode: u32, value: i32) -> Vec<u8> {
        let mut bytes = typecode.to_le_bytes().to_vec();
        bytes.extend(value.to_le_bytes());
        bytes
    }

    pub(super) fn legacy_chunk(typecode: u32, body: &[u8]) -> Vec<u8> {
        let mut protected = body.to_vec();
        protected.extend(crate::chunks::crc16(0, body).to_le_bytes());
        chunk(typecode, &protected)
    }

    pub(super) fn archive(points: &[[f64; 3]]) -> Vec<u8> {
        let mut data = crate::chunks::MAGIC.to_vec();
        data.extend(*b"       1");
        data.extend(chunk(TCODE_COMMENT, b"legacy"));
        for point in points {
            let body = point
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>();
            data.extend(chunk(TCODE_RH_POINT, &body));
        }
        data
    }

    pub(super) fn unit_record(version: i32, unit: i32) -> Vec<u8> {
        let mut units = version.to_le_bytes().to_vec();
        units.extend(unit.to_le_bytes());
        for tolerance in [0.01_f64, 0.02, 0.03] {
            units.extend(tolerance.to_le_bytes());
        }
        chunk(TCODE_UNIT_AND_TOLERANCES, &units)
    }

    fn v1_settings_archive() -> Vec<u8> {
        let mut data = archive(&[]);
        data.extend(unit_record(1, 4));
        for typecode in [
            super::document::NAMED_CPLANE,
            super::document::NAMED_VIEW,
            super::document::VIEWPORT,
        ] {
            data.extend(chunk(typecode, &short(TCODE_ENDOFTABLE, 0)));
        }
        data.extend(short(TCODE_ENDOFTABLE, 0));
        data.extend(short(TCODE_ENDOFFILE, 0));
        data
    }

    pub(super) fn v1_plane() -> Vec<u8> {
        [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect()
    }

    pub(super) fn v1_string(value: &str) -> Vec<u8> {
        let bytes = value.as_bytes();
        let mut result = (i32::try_from(bytes.len()).expect("fixture value fits i32"))
            .to_le_bytes()
            .to_vec();
        result.extend(bytes);
        result
    }

    fn v1_annotation_records() -> Vec<Vec<u8>> {
        let plane = v1_plane();
        let mut text = 2_i32.to_le_bytes().to_vec();
        text.extend(0_i32.to_le_bytes());
        text.extend(&plane);
        text.extend(v1_string("text"));
        text.extend(0_i32.to_le_bytes());
        text.extend(1_i32.to_le_bytes());
        text.extend(v1_string("Arial"));
        text.extend(700_i32.to_le_bytes());
        text.extend(2.0_f64.to_le_bytes());

        let mut leader = 1_i32.to_le_bytes().to_vec();
        leader.extend(0_i32.to_le_bytes());
        leader.extend(&plane);
        leader.extend(0_i32.to_le_bytes());
        leader.extend(1_i32.to_le_bytes());
        leader.extend(2_i32.to_le_bytes());
        for point in [[0.0_f64, 0.0, 0.0], [1.0, 2.0, 0.0]] {
            for value in point {
                leader.extend(value.to_le_bytes());
            }
        }

        let mut linear = 1_i32.to_le_bytes().to_vec();
        linear.extend(10_i32.to_le_bytes());
        linear.extend(&plane);
        for index in 0..11 {
            for value in [f64::from(index), 0.0, 0.0] {
                linear.extend(value.to_le_bytes());
            }
        }
        linear.extend(v1_string("linear"));
        linear.extend(v1_string("default"));
        linear.extend(1_i32.to_le_bytes());
        linear.extend(0_i32.to_le_bytes());
        linear.extend(1_i32.to_le_bytes());

        let mut angular = 1_i32.to_le_bytes().to_vec();
        angular.extend(6_i32.to_le_bytes());
        angular.extend(&plane);
        angular.extend(0.5_f64.to_le_bytes());
        angular.extend(4.0_f64.to_le_bytes());
        for value in [1.0_f64, 2.0, 3.0, 4.0] {
            angular.extend(value.to_le_bytes());
        }
        for index in 0..5 {
            for value in [f64::from(index), 1.0, 0.0] {
                angular.extend(value.to_le_bytes());
            }
        }
        angular.extend(v1_string("angular"));
        angular.extend(v1_string("default"));
        angular.extend(0_i32.to_le_bytes());
        angular.extend(0_i32.to_le_bytes());
        angular.extend(1_i32.to_le_bytes());

        let mut radial = 1_i32.to_le_bytes().to_vec();
        radial.extend(8_i32.to_le_bytes());
        radial.extend(&plane);
        for index in 0..5 {
            for value in [f64::from(index), 2.0, 0.0] {
                radial.extend(value.to_le_bytes());
            }
        }
        radial.extend(v1_string("radial"));
        radial.extend(v1_string("default"));
        radial.extend(0_i32.to_le_bytes());
        radial.extend(0_i32.to_le_bytes());
        radial.extend(1_i32.to_le_bytes());

        [
            (TCODE_TEXT_BLOCK, text),
            (TCODE_ANNOTATION_LEADER, leader),
            (TCODE_LINEAR_DIMENSION, linear),
            (TCODE_ANGULAR_DIMENSION, angular),
            (TCODE_RADIAL_DIMENSION, radial),
        ]
        .into_iter()
        .map(|(typecode, body)| chunk(typecode, &body))
        .collect()
    }

    fn rhinoio_curve_object() -> Vec<u8> {
        rhinoio_line(false, &[&[0.0, 0.0, 0.0], &[1.0, 2.0, 3.0]])
    }

    fn rhinoio_line(rational: bool, poles: &[&[f64]; 2]) -> Vec<u8> {
        let dimension = poles[0].len() - usize::from(rational);
        let mut body = 100_i32.to_le_bytes().to_vec();
        body.extend(
            i32::try_from(dimension)
                .expect("fixture value fits i32")
                .to_le_bytes(),
        );
        body.extend(i32::from(rational).to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        for value in [0.0_f64, 1.0] {
            body.extend(value.to_le_bytes());
        }
        for value in poles.iter().copied().flatten() {
            body.extend(value.to_le_bytes());
        }
        let data = chunk(TCODE_RHINOIO_OBJECT_DATA, &body);
        chunk(TCODE_RHINOIO_OBJECT_NURBS_CURVE, &data)
    }

    fn rhinoio_square_brep() -> Vec<u8> {
        let corners = [[0.0_f64, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let int = |body: &mut Vec<u8>, values: &[i32]| {
            body.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        let real = |body: &mut Vec<u8>, values: &[f64]| {
            body.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        let sides = || (0..4_usize).map(|side| (corners[side], corners[(side + 1) % 4]));
        let mut body = 101_i32.to_le_bytes().to_vec();
        int(&mut body, &[4]);
        for ([a, b], [c, d]) in sides() {
            int(&mut body, &[1]);
            body.extend(rhinoio_line(false, &[&[a, b], &[c, d]]));
        }
        int(&mut body, &[4]);
        for ([a, b], [c, d]) in sides() {
            int(&mut body, &[1]);
            body.extend(rhinoio_line(false, &[&[a, b, 0.0], &[c, d, 0.0]]));
        }
        int(&mut body, &[1]);
        body.extend(rhinoio_surface_object());
        int(&mut body, &[4]);
        for (index, [x, y]) in (0_i32..).zip(corners) {
            int(&mut body, &[index]);
            real(&mut body, &[x, y, 0.0]);
            int(&mut body, &[2, (index + 3) % 4, index]);
            real(&mut body, &[0.001]);
        }
        int(&mut body, &[4]);
        for index in 0_i32..4 {
            int(&mut body, &[index, index]);
            real(&mut body, &[0.0, 1.0]);
            int(&mut body, &[index, (index + 1) % 4, 1, index]);
            real(&mut body, &[0.002]);
        }
        int(&mut body, &[4]);
        for index in 0_i32..4 {
            int(&mut body, &[index, index]);
            real(&mut body, &[0.0, 1.0]);
            int(&mut body, &[index, index, (index + 1) % 4, 0, 1, 0, 0]);
            real(&mut body, &[0.0; 10]);
        }
        int(&mut body, &[1, 0, 4, 0, 1, 2, 3, 1, 0]);
        int(&mut body, &[1, 0, 1, 0, 0, 0]);
        real(&mut body, &[0.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
        let data = chunk(TCODE_RHINOIO_OBJECT_DATA, &body);
        chunk(TCODE_RHINOIO_OBJECT_BREP, &data)
    }

    fn rhinoio_surface_object() -> Vec<u8> {
        let mut body = 101_i32.to_le_bytes().to_vec();
        body.extend(3_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(2_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend([0.0_f64, 1.0].into_iter().flat_map(f64::to_le_bytes));
        body.extend([0.0_f64, 1.0].into_iter().flat_map(f64::to_le_bytes));
        for point in [
            [0.0_f64, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            for value in point {
                body.extend(value.to_le_bytes());
            }
        }
        let data = chunk(TCODE_RHINOIO_OBJECT_DATA, &body);
        chunk(TCODE_RHINOIO_OBJECT_NURBS_SURFACE, &data)
    }

    fn rhinoio_brep_object() -> Vec<u8> {
        let curve = rhinoio_curve_object();
        let surface = rhinoio_surface_object();
        let mut body = 100_i32.to_le_bytes().to_vec();
        body.extend(1_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(&curve);
        body.extend(1_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(&curve);
        body.extend(1_i32.to_le_bytes());
        body.extend(&surface);
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        for value in [0.0_f64, 0.0, 0.0] {
            body.extend(value.to_le_bytes());
        }
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0.0_f64.to_le_bytes());

        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0.0_f64.to_le_bytes());
        body.extend(1.0_f64.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0.0_f64.to_le_bytes());

        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0.0_f64.to_le_bytes());
        body.extend(1.0_f64.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        for value in [0.001_f64, 0.001] {
            body.extend(value.to_le_bytes());
        }
        for point in [[0.0_f64, 0.0, 0.0], [1.0, 1.0, 0.0]] {
            for value in point {
                body.extend(value.to_le_bytes());
            }
        }
        for value in [0.001_f64, 0.001] {
            body.extend(value.to_le_bytes());
        }

        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());

        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 1.0] {
            body.extend(value.to_le_bytes());
        }
        let data = chunk(TCODE_RHINOIO_OBJECT_DATA, &body);
        chunk(TCODE_RHINOIO_OBJECT_BREP, &data)
    }

    pub(super) fn legacy_line(from: [f64; 3], to: [f64; 3], dimension: u8) -> Vec<u8> {
        legacy_lines(&[[from, to]], dimension)
    }

    fn legacy_lines(segments: &[[[f64; 3]; 2]], dimension: u8) -> Vec<u8> {
        let mut curve = vec![dimension, 0];
        curve.extend(
            u16::try_from(segments.len())
                .expect("fixture value fits u16")
                .to_le_bytes(),
        );
        let bounds = [segments[0][0], segments[segments.len() - 1][1]];
        for point in bounds {
            for value in &point[..usize::from(dimension)] {
                curve.extend(value.to_le_bytes());
            }
        }
        for [from, to] in segments {
            curve.extend(legacy_line_segment(*from, *to, dimension));
        }
        legacy_chunk(
            TCODE_LEGACY_CRV,
            &legacy_chunk(TCODE_LEGACY_CRVSTUFF, &curve),
        )
    }

    fn legacy_curve_of(splines: &[Vec<u8>]) -> Vec<u8> {
        let mut curve = vec![3, 0];
        curve.extend(
            u16::try_from(splines.len())
                .expect("fixture value fits u16")
                .to_le_bytes(),
        );
        curve.extend([0_u8; 48]);
        for spline in splines {
            curve.extend(legacy_chunk(
                TCODE_LEGACY_SPL,
                &legacy_chunk(TCODE_LEGACY_SPLSTUFF, spline),
            ));
        }
        legacy_chunk(
            TCODE_LEGACY_CRV,
            &legacy_chunk(TCODE_LEGACY_CRVSTUFF, &curve),
        )
    }

    fn legacy_line_segment(from: [f64; 3], to: [f64; 3], dimension: u8) -> Vec<u8> {
        let mut spline = vec![dimension, 0, 2];
        spline.extend(2_u16.to_le_bytes());
        spline.extend([0, 0]);
        for value in from[..usize::from(dimension)]
            .iter()
            .chain(&to[..usize::from(dimension)])
        {
            spline.extend(value.to_le_bytes());
        }
        spline.extend(0.0_f64.to_le_bytes());
        spline.extend(1.0_f64.to_le_bytes());
        for point in [from, to] {
            for value in &point[..usize::from(dimension)] {
                spline.extend(value.to_le_bytes());
            }
        }
        legacy_chunk(
            TCODE_LEGACY_SPL,
            &legacy_chunk(TCODE_LEGACY_SPLSTUFF, &spline),
        )
    }

    fn legacy_trim(from: [f64; 3], to: [f64; 3], flags: u8) -> Vec<u8> {
        let edge = (flags & 1 != 0).then(|| legacy_line(from, to, 3));
        legacy_trim_with(flags, false, &legacy_line(from, to, 2), edge.as_deref())
    }

    fn legacy_trim_with(flags: u8, reversed: bool, pcurve: &[u8], edge: Option<&[u8]>) -> Vec<u8> {
        let mut stuff = vec![flags];
        stuff.extend(i32::from(reversed).to_le_bytes());
        stuff.extend(0_i32.to_le_bytes());
        stuff.extend(0_i32.to_le_bytes());
        stuff.extend(0.001_f64.to_le_bytes());
        stuff.extend(0.001_f64.to_le_bytes());
        stuff.extend(pcurve);
        stuff.extend(edge.unwrap_or_default());
        legacy_chunk(
            TCODE_LEGACY_TRM,
            &legacy_chunk(TCODE_LEGACY_TRMSTUFF, &stuff),
        )
    }

    fn legacy_surface() -> Vec<u8> {
        let mut stuff = vec![3, 0, 1, 1];
        stuff.extend(1_u16.to_le_bytes());
        stuff.extend(1_u16.to_le_bytes());
        stuff.extend([0, 0, 0, 0, 0, 0]);
        for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
            stuff.extend(value.to_le_bytes());
        }
        for _ in 0..2 {
            stuff.extend(0.0_f64.to_le_bytes());
            stuff.extend(1.0_f64.to_le_bytes());
        }
        for point in [
            [0.0_f64, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            for value in point {
                stuff.extend(value.to_le_bytes());
            }
        }
        legacy_chunk(
            TCODE_LEGACY_SRF,
            &legacy_chunk(TCODE_LEGACY_SRFSTUFF, &stuff),
        )
    }

    #[track_caller]
    fn sealed_v1(data: &[u8], expectation: &str) -> cadmpeg_ir::codec::DecodeResult {
        crate::decode::seal_for_test(decode_v1(data).expect(expectation), false)
    }

    fn legacy_face_archive_of(trims: &[Vec<u8>], glue: &[u16]) -> Vec<u8> {
        legacy_face_archive_in(0, trims, glue)
    }

    fn legacy_face_archive_in(boundary_type: i32, trims: &[Vec<u8>], glue: &[u16]) -> Vec<u8> {
        let mut archive = crate::chunks::MAGIC.to_vec();
        archive.extend(*b"       1");
        archive.extend(chunk(TCODE_COMMENT, b"legacy face"));
        archive.extend(legacy_face(Some((boundary_type, trims)), glue));
        archive
    }

    fn legacy_boundary(boundary_type: i32, trims: &[Vec<u8>]) -> Vec<u8> {
        let mut boundary = (i32::try_from(trims.len()).expect("fixture value fits i32"))
            .to_le_bytes()
            .to_vec();
        boundary.extend(boundary_type.to_le_bytes());
        for value in [0.0_f64, 0.0, 1.0, 1.0] {
            boundary.extend(value.to_le_bytes());
        }
        boundary.extend(trims.concat());
        legacy_chunk(
            TCODE_LEGACY_BND,
            &legacy_chunk(TCODE_LEGACY_BNDSTUFF, &boundary),
        )
    }

    fn legacy_face(boundary: Option<(i32, &[Vec<u8>])>, glue: &[u16]) -> Vec<u8> {
        let mut face = 0_i32.to_le_bytes().to_vec();
        face.extend(0_i32.to_le_bytes());
        face.extend((if boundary.is_some() { 3_i32 } else { 1 }).to_le_bytes());
        for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
            face.extend(value.to_le_bytes());
        }
        face.extend((i32::try_from(glue.len()).expect("fixture value fits i32")).to_le_bytes());
        for value in glue {
            face.extend(value.to_le_bytes());
        }
        face.extend(legacy_surface());
        if let Some((boundary_type, trims)) = boundary {
            face.extend(legacy_boundary(boundary_type, trims));
        }
        legacy_chunk(
            TCODE_LEGACY_FAC,
            &legacy_chunk(TCODE_LEGACY_FACSTUFF, &face),
        )
    }

    fn legacy_square_trims(flags: u8) -> Vec<Vec<u8>> {
        let corners = [
            [0.0_f64, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        (0..4)
            .map(|index| legacy_trim(corners[index], corners[(index + 1) % 4], flags))
            .collect()
    }

    fn legacy_face_archive() -> Vec<u8> {
        legacy_face_archive_of(&legacy_square_trims(1), &[])
    }

    #[test]
    fn v1_mesh_keeps_its_texture_coordinates() {
        let mut geometry = 3_i32.to_le_bytes().to_vec();
        for value in [1_i32, 0, 1] {
            geometry.extend(value.to_le_bytes());
        }
        for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
            geometry.extend(value.to_le_bytes());
        }
        for point in [[0_u16, 0, 0], [65535, 0, 0], [0, 65535, 0]] {
            geometry.extend(point.into_iter().flat_map(u16::to_le_bytes));
        }
        geometry.extend([0_u16, 1, 2, 2].into_iter().flat_map(u16::to_le_bytes));
        for uv in [[0_u16, 0], [65535, 0], [13107, 65535]] {
            geometry.extend(uv.into_iter().flat_map(u16::to_le_bytes));
        }
        let mut data = archive(&[]);
        data.extend(chunk(
            TCODE_MESH_OBJECT,
            &chunk(TCODE_COMPRESSED_MESH_GEOMETRY, &geometry),
        ));

        let decoded = decode_v1(&data).expect("decode the version 1 archive");
        let [mesh] = decoded.ir.model.tessellations.as_slice() else {
            panic!("one mesh: {:?}", decoded.body.losses);
        };
        let [channel] = mesh.channels() else {
            panic!("one channel");
        };
        assert_eq!(channel.kind(), crate::mesh::CHANNEL_UV);
        let expected = [0.0_f32, 0.0, 1.0, 0.0, 0.2, 1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(channel.data(), expected);
    }

    #[test]
    fn v1_unset_angular_tolerance_keeps_decoded_points() {
        let mut data = archive(&[[1.0, 2.0, 3.0]]);
        let mut units = 1_i32.to_le_bytes().to_vec();
        units.extend(2_i32.to_le_bytes());
        for value in [0.01_f64, 0.02, 0.0] {
            units.extend(value.to_le_bytes());
        }
        data.extend(chunk(TCODE_UNIT_AND_TOLERANCES, &units));
        let decoded = decode_v1(&data).expect("unset angular tolerance must decode");
        assert_eq!(decoded.ir.geometry.points.len(), 1);
        assert_eq!(
            decoded.ir.tolerances.angular,
            CadIr::empty().tolerances.angular
        );
        assert!(decoded.body.losses.iter().any(|loss| {
            loss.code == RhinoLossCode::RedundantFieldRepaired.kind()
                && loss.message.contains("angular tolerance 0")
        }));
    }

    #[test]
    fn v1_geometry_decodes_without_optional_leading_comment() {
        let original = archive(&[[1.0, 2.0, 3.0], [-4.0, 5.0, 6.0]]);
        let comment =
            chunk_at(&original, 32, original.len(), ArchiveVersion::V1, false).expect("comment");
        let mut missing = original.clone();
        missing.drain(32..comment.next_offset());
        let expected = decode_v1(&original).expect("original");
        let actual = decode_v1(&missing).expect("optional comment absent");
        assert_eq!(actual.ir.geometry.points, expected.ir.geometry.points);
        assert!(actual
            .body
            .losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::ContainerScanDiagnostic.kind()));
        missing.truncate(35);
        assert!(
            matches!(
                decode_v1(&missing),
                Err(cadmpeg_core::CodecError::Malformed(ref message))
                    if message.contains("exceeds bound")
            ),
            "unbounded chunk is still refused"
        );
    }

    #[test]
    fn v1_flat_points_decode_to_neutral_points() {
        let result = sealed_v1(
            &archive(&[[1.0, 2.0, 3.0], [-4.0, 5.0, 6.0]]),
            "valid V1 point archive",
        );
        assert_eq!(result.ir().geometry.points.len(), 2);
        assert_eq!(
            result.ir().geometry.points[0].position().get(),
            Point3::new(1.0, 2.0, 3.0)
        );
        assert!(result.report().geometry_transferred());
    }

    #[test]
    fn v1_point_that_does_not_decode_is_given_up_alone() {
        let mut data = archive(&[[1.0, 2.0, 3.0]]);
        let short_offset = data.len();
        data.extend(chunk(TCODE_RH_POINT, &[0; 16]));
        let nonfinite = [1.0_f64, f64::NAN, 3.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        data.extend(chunk(TCODE_RH_POINT, &nonfinite));
        data.extend_from_slice(&archive(&[[4.0, 5.0, 6.0]])[archive(&[]).len()..]);

        let decoded = decode_v1(&data).expect("the other points decode");
        assert_eq!(
            decoded
                .ir
                .geometry
                .points
                .iter()
                .map(|point| point.position().get())
                .collect::<Vec<_>>(),
            [Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)]
        );
        let given_up = decoded
            .body
            .losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect::<Vec<_>>();
        assert_eq!(given_up.len(), 2, "{given_up:?}");
        assert!(given_up[0]
            .message
            .contains(&format!("offset={short_offset}")));
    }

    #[test]
    fn v1_curve_without_an_end_point_is_given_up_alone() {
        let line = rational_line(1, [([0.0; 3], 1.0), ([1.0, 0.0, 0.0], 1.0)]);
        let endless = rational_spline(
            1,
            &[0.0, 1.0, 2.0, 3.0],
            &[
                ([0.0; 3], 1.0),
                ([1.0, 0.0, 0.0], -1.0),
                ([2.0, 0.0, 0.0], 1.0),
            ],
        );
        let mut data = archive(&[[1.0, 2.0, 3.0]]);
        let offset = data.len();
        data.extend(legacy_curve_of(&[line.clone(), endless]));
        data.extend(legacy_curve_of(&[line]));

        let decoded = decode_v1(&data).expect("the other records decode");
        assert_eq!(decoded.ir.geometry.curves.len(), 1);
        assert_eq!(decoded.ir.geometry.points.len(), 3);
        let given_up = decoded
            .body
            .losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect::<Vec<_>>();
        assert_eq!(given_up.len(), 1, "{given_up:?}");
        assert!(given_up[0].message.contains(&format!("offset={offset}")));
    }

    #[test]
    fn v1_point_suffix_is_retained_with_the_typed_projection() {
        let mut data = crate::chunks::MAGIC.to_vec();
        data.extend(*b"       1");
        data.extend(chunk(TCODE_COMMENT, b"legacy"));
        let point_offset = data.len();
        let mut point_body = [1.0_f64, 2.0, 3.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        point_body.extend([0xde, 0xad]);
        let point = chunk(TCODE_RH_POINT, &point_body);
        data.extend(&point);

        let result =
            EditableDecodeResult::from(sealed_v1(&data, "valid V1 point with attribute suffix"));
        assert_eq!(result.ir().geometry.points.len(), 1);
        let retained = result.source_fidelity().retained_records();
        assert_eq!(retained.len(), 1);
        let record = retained.values().next().expect("typed source boundary");
        assert_eq!(
            record.offset(),
            cadmpeg_core::decode::u64_from_index(point_offset)
        );
        assert_eq!(record.data(), Some(point.as_slice()));
    }

    #[test]
    fn v1_settings_presentation_records_are_typed_and_table_end_is_structural() {
        let result = EditableDecodeResult::from(sealed_v1(
            &v1_settings_archive(),
            "valid V1 settings stream",
        ));
        assert_eq!(result.ir().tolerances.linear.get(), 10.0);
        let retained = result.source_fidelity().retained_records();
        assert_eq!(
            retained
                .keys()
                .filter(|id| id.as_str().starts_with("rhino:legacy:record#"))
                .count(),
            3
        );
        assert!(retained.values().all(|record| record.untyped().is_empty()));
        assert_eq!(result.report().losses, []);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("ffffffff")));
    }

    #[test]
    fn v1_settings_without_a_typed_reading_are_not_objects() {
        let settings = [
            (0x0020_0001, "V1 annotation settings"),
            (0x0040_0020, "V1 render-mesh settings"),
        ];
        let unknown = 0x0040_0021;
        let mut bytes = archive(&[[1.0, 2.0, 3.0]]);
        for typecode in settings
            .map(|(typecode, _)| typecode)
            .into_iter()
            .chain([unknown])
        {
            bytes.extend(chunk(typecode, &[0; 80]));
        }
        let result = EditableDecodeResult::from(sealed_v1(&bytes, "settings are retained"));
        assert_eq!(result.ir().geometry.points.len(), 1);
        let charged = |code: RhinoLossCode| {
            cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.kind())
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let typed = charged(RhinoLossCode::SettingsRecordNotTyped);
        assert_eq!(typed.len(), settings.len());
        for (message, (typecode, name)) in typed.iter().zip(settings) {
            assert!(message.contains(name), "{message}");
            assert!(message.contains(&format!("{typecode:#010x}")), "{message}");
        }
        let [family] = charged(RhinoLossCode::ObjectFamilyNotTransferred)
            .try_into()
            .expect("only the unknown typecode is a family");
        assert!(family.contains("0x00400021"), "{family}");
        let retained = result.source_fidelity().retained_records();
        for typecode in ["00200001", "00400020", "00400021"] {
            assert!(retained.iter().any(|(id, record)| {
                id.as_str().contains(typecode) && record.data().is_some_and(|data| data.len() == 88)
            }));
        }
    }

    #[test]
    fn v1_malformed_direct_record_is_retained_atomically() {
        let mut bytes = archive(&[[1.0, 2.0, 3.0]]);
        let record_offset = bytes.len();
        let record = chunk(0x0020_0004, b"legacy annotation payload");
        bytes.extend(&record);

        let result =
            EditableDecodeResult::from(sealed_v1(&bytes, "framed malformed direct V1 record"));
        assert_eq!(result.ir().geometry.points.len(), 1);
        let retained = &result.source_fidelity().retained_records();
        assert_eq!(retained.len(), 3);
        let (malformed_id, malformed) = retained
            .iter()
            .find(|(id, _)| id.as_str().starts_with("rhino:legacy:record#00200004-"))
            .expect("the malformed direct record is retained under its typecode");
        assert_eq!(
            malformed.untyped().iter().copied().collect::<Vec<_>>(),
            [cadmpeg_core::decode::ArenaClass::Model]
        );
        assert!(retained
            .iter()
            .filter(|(id, _)| *id != malformed_id && !id.as_str().starts_with("rhino:source:part#"))
            .all(|(_, record)| record.untyped().is_empty()));
        crate::container::tests::assert_part_given_up(
            result.ir(),
            result.source_fidelity(),
            &result.report().losses,
            ("v1-record", record_offset),
            None,
            malformed_id.as_str(),
            Cause::Unreadable,
        );
        assert_eq!(
            malformed.offset(),
            cadmpeg_core::decode::u64_from_index(record_offset)
        );
        assert_eq!(
            malformed.byte_len(),
            cadmpeg_core::decode::u64_from_index(record.len())
        );
        assert_eq!(malformed.data(), Some(record.as_slice()));
        assert_eq!(malformed.stream(), "");
        assert!(malformed_id
            .as_str()
            .starts_with("rhino:legacy:record#00200004-"));
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != RhinoLossCode::ObjectFamilyNotTransferred.kind()));
    }

    #[test]
    fn v1_direct_annotations_and_preclass_nurbs_are_typed() {
        let mut bytes = archive(&[]);
        let mut direct_records = v1_annotation_records();
        direct_records[0].extend([0xde, 0xad]);
        let body_len = i32::try_from(direct_records[0].len() - 8).expect("fixture value fits i32");
        direct_records[0][4..8].copy_from_slice(&body_len.to_le_bytes());
        for record in direct_records {
            bytes.extend(record);
        }
        bytes.extend(rhinoio_curve_object());
        bytes.extend(rhinoio_surface_object());
        bytes.extend(rhinoio_brep_object());

        let result = EditableDecodeResult::from(sealed_v1(&bytes, "valid V1 direct records"));
        let namespace = result
            .ir()
            .native
            .namespace_any("rhino")
            .expect("Rhino native namespace");
        let records = namespace
            .arenas()
            .get("legacy_v1_records")
            .expect("typed V1 direct arena");
        assert_eq!(records.len(), 8);
        let kinds = records
            .iter()
            .filter_map(|record| record.field("payload"))
            .filter_map(|payload| {
                payload
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| kind.as_str() == "Annotation")
                .count(),
            5
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| kind.as_str() == "NurbsCurve")
                .count(),
            1
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| kind.as_str() == "NurbsSurface")
                .count(),
            1
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| kind.as_str() == "NurbsBrep")
                .count(),
            1
        );
        assert_eq!(wire::coverage(result.report())["legacy_v1_annotations"], 5);
        assert_eq!(wire::coverage(result.report())["legacy_v1_nurbs_curves"], 1);
        assert_eq!(
            wire::coverage(result.report())["legacy_v1_nurbs_surfaces"],
            1
        );
        assert_eq!(wire::coverage(result.report())["legacy_v1_nurbs_breps"], 1);
        assert_eq!(result.source_fidelity().retained_records().len(), 8);
        assert!(result
            .source_fidelity()
            .retained_records()
            .values()
            .any(|record| record
                .data()
                .is_some_and(|data| data.ends_with(&[0xde, 0xad]))));
    }

    #[test]
    fn v1_preclass_curve_and_surface_give_neutral_geometry() {
        let mut bytes = archive(&[]);
        bytes.extend(unit_record(1, 2));
        bytes.extend(rhinoio_line(
            true,
            &[&[0.0, 0.0, 0.0, 1.0], &[2.0, 4.0, 6.0, 2.0]],
        ));
        bytes.extend(rhinoio_surface_object());
        let result = sealed_v1(&bytes, "V1 pre-class curve and surface");
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies.len(), 1, "{:?}", result.report());
        assert_eq!(geometry.edges.len(), 1);
        let position = |end: &str| {
            geometry
                .points
                .iter()
                .find(|point| point.id.as_str().ends_with(end))
                .expect("an end point")
                .position()
                .get()
        };
        assert_eq!(position(".start"), Point3::new(0.0, 0.0, 0.0));
        assert_eq!(position(".end"), Point3::new(1.0, 2.0, 3.0));
        let [surface] = geometry.surfaces.as_slice() else {
            panic!("one surface: {:?}", geometry.surfaces);
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &surface.geometry
        else {
            panic!("a NURBS surface");
        };
        assert_eq!((surface.u_degree(), surface.v_degree()), (1, 1));
        assert!(result.report().losses.is_empty(), "{:?}", result.report());
    }

    #[test]
    fn v1_preclass_brep_gives_neutral_topology() {
        let mut bytes = archive(&[]);
        bytes.extend(unit_record(1, 2));
        bytes.extend(rhinoio_square_brep());
        let result = sealed_v1(&bytes, "V1 pre-class Brep");
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies.len(), 1, "{:?}", result.report());
        assert_eq!(geometry.faces.len(), 1);
        assert_eq!(geometry.loops.len(), 1);
        assert_eq!(geometry.coedges.len(), 4);
        assert_eq!(geometry.edges.len(), 4);
        assert_eq!(geometry.vertices.len(), 4);
        assert_eq!(geometry.pcurves.len(), 4);
        for edge in &geometry.edges {
            assert_eq!(
                edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                Some(0.002)
            );
        }
        assert!(result.report().losses.is_empty(), "{:?}", result.report());
        let report = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model");
        assert!(report.is_ok(), "{report:?}");
    }

    #[test]
    fn v1_preclass_brep_drops_only_face_without_loops() {
        let brep_chunk = rhinoio_square_brep();
        let parsed = chunk_at(&brep_chunk, 0, brep_chunk.len(), ArchiveVersion::V1, false)
            .expect("preclass chunk");
        let mut brep = super::v1_nurbs_brep(&brep_chunk, &parsed).expect("parse preclass brep");
        brep.faces.push(super::V1BrepFace {
            index: 1,
            loop_indices: Vec::new(),
            surface_index: 0,
            reversed: false,
        });
        let validated = super::preclass::brep(&brep, &parsed, super::MillimeterScale::IDENTITY)
            .expect("valid brep");
        assert_eq!(validated.raw().faces.len(), 1);
        assert!(
            validated
                .raw()
                .losses
                .iter()
                .any(|loss| loss.code == RhinoLossCode::TopologyBrepFallback.kind()),
            "{:?}",
            validated.raw().losses
        );
    }

    #[test]
    fn v1_preclass_brep_transfer_reports_dropped_face_and_remaps_faces() {
        let brep_chunk = rhinoio_square_brep();
        let parsed = chunk_at(&brep_chunk, 0, brep_chunk.len(), ArchiveVersion::V1, false)
            .expect("preclass chunk");

        // Face 0 without loops is dropped while a stale loop WITH a trim (inserted
        // at index 0, NOT as the last loop) still names face 0. Face 1 keeps its own
        // loop, trims, edges, and surface; clean sequential indices must produce no
        // RedundantFieldRepaired warning after dropping face 0.
        let mut brep = super::v1_nurbs_brep(&brep_chunk, &parsed).expect("parse preclass brep");
        let mut kept = brep.faces.pop().expect("square face");
        kept.index = 1;
        kept.loop_indices = kept.loop_indices.into_iter().map(|i| i + 1).collect();
        for boundary in &mut brep.loops {
            boundary.index += 1;
            boundary.face_index = 1;
            boundary.trim_indices = boundary.trim_indices.iter().map(|i| i + 1).collect();
        }
        for trim in &mut brep.trims {
            trim.index += 1;
            trim.loop_index += 1;
            if trim.edge_index >= 0 {
                trim.edge_index += 1;
            }
        }
        for edge in &mut brep.edges {
            edge.index += 1;
            edge.trim_indices = edge.trim_indices.iter().map(|i| i + 1).collect();
        }
        for vertex in &mut brep.vertices {
            vertex.edge_indices = vertex.edge_indices.iter().map(|i| i + 1).collect();
        }
        let mut stale_edge = brep.edges[0].clone();
        stale_edge.index = 0;
        stale_edge.trim_indices = vec![0];
        brep.edges.insert(0, stale_edge);
        let mut stale_trim = brep.trims[0].clone();
        stale_trim.index = 0;
        stale_trim.loop_index = 0;
        stale_trim.edge_index = 0;
        brep.trims.insert(0, stale_trim);
        brep.loops.insert(
            0,
            super::V1BrepLoop {
                index: 0,
                trim_indices: vec![0],
                loop_type: 1,
                face_index: 0,
            },
        );
        brep.faces.push(super::V1BrepFace {
            index: 0,
            loop_indices: Vec::new(),
            surface_index: 0,
            reversed: false,
        });
        brep.faces.push(kept);
        let validated = super::preclass::brep(&brep, &parsed, super::MillimeterScale::IDENTITY)
            .expect("valid brep");
        assert_eq!(validated.raw().faces.len(), 1);
        assert_eq!(validated.raw().faces[0].index, 0);
        assert_eq!(validated.raw().loops.len(), 1);
        assert_eq!(validated.raw().loops[0].index, 0);
        assert_eq!(validated.raw().loops[0].face, 0);
        assert!(
            !validated
                .warnings()
                .iter()
                .any(|warning| warning.code == Some(RhinoLossCode::RedundantFieldRepaired)),
            "clean sequential indices after dropping face 0 must not warn RedundantFieldRepaired: {:?}",
            validated.warnings()
        );

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::desktop();
        let (ctx, root) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&brep_chunk, &arena, &policy)
                .expect("ctx");
        let mut ir = CadIr::empty();
        let mut annotations = cadmpeg_ir::Annotations::default();
        let record = cadmpeg_ir::ids::UnknownId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "legacy", "brep"),
            cadmpeg_ir::identity_key!("0"),
        );
        let losses = super::transfer_brep(
            crate::mesh::MeshExpand::new(&ctx, root),
            &mut ir,
            &mut annotations,
            &validated,
            "v1-preclass-brep",
            &record,
        )
        .expect("transfer brep");
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == RhinoLossCode::TopologyBrepFallback.kind()),
            "transfer_brep must forward preclass brep losses: {losses:?}"
        );

        // Two faces with swapped stated indices [1, 0] and loops correct by position
        // must still decode as on main with the repaired-index warning.
        let mut swapped = super::v1_nurbs_brep(&brep_chunk, &parsed).expect("parse preclass brep");
        let first_reversed = swapped.faces[0].reversed;
        swapped.faces[0].index = 1;
        swapped.faces.push(super::V1BrepFace {
            index: 0,
            loop_indices: vec![1],
            surface_index: 0,
            reversed: first_reversed,
        });
        let first_trim_indices = swapped.loops[0].trim_indices.clone();
        let first_loop_type = swapped.loops[0].loop_type;
        let trim_base = swapped.trims.len();
        let edge_base = swapped.edges.len();
        let mut second_trims = Vec::new();
        for (i, trim_idx) in first_trim_indices.iter().enumerate() {
            let trim_slot = usize::try_from(*trim_idx).expect("trim index fits usize");
            let mut trim = swapped.trims[trim_slot].clone();
            let new_trim_idx = i32::try_from(trim_base + i).expect("trim index fits i32");
            let new_edge_idx = i32::try_from(edge_base + i).expect("edge index fits i32");
            let edge_slot = usize::try_from(trim.edge_index).expect("edge index fits usize");
            let mut edge = swapped.edges[edge_slot].clone();
            edge.index = new_edge_idx;
            edge.trim_indices = vec![new_trim_idx];
            for vertex_idx in edge.vertex_indices {
                let vertex_slot = usize::try_from(vertex_idx).expect("vertex index fits usize");
                swapped.vertices[vertex_slot]
                    .edge_indices
                    .push(new_edge_idx);
            }
            swapped.edges.push(edge);
            trim.index = new_trim_idx;
            trim.loop_index = 1;
            trim.edge_index = new_edge_idx;
            second_trims.push(new_trim_idx);
            swapped.trims.push(trim);
        }
        swapped.loops.push(super::V1BrepLoop {
            index: 1,
            trim_indices: second_trims,
            loop_type: first_loop_type,
            face_index: 1,
        });
        let validated_swapped =
            super::preclass::brep(&swapped, &parsed, super::MillimeterScale::IDENTITY)
                .expect("swapped stated indices with positional loops must decode");
        assert_eq!(validated_swapped.raw().faces.len(), 2);
        assert_eq!(validated_swapped.raw().loops[0].face, 0);
        assert_eq!(validated_swapped.raw().loops[1].face, 1);
        assert!(
            validated_swapped
                .warnings()
                .iter()
                .any(|warning| warning.code == Some(RhinoLossCode::RedundantFieldRepaired)),
            "expected RedundantFieldRepaired warning for swapped stated face indices: {:?}",
            validated_swapped.warnings()
        );
    }

    #[test]
    fn v1_annotations_give_presentations_and_dimensions() {
        use cadmpeg_ir::pmi::{PmiDefinition, PmiQuantity, PmiValue, PresentationForm};

        let mut bytes = archive(&[]);
        for record in v1_annotation_records() {
            bytes.extend(record);
        }
        let result = sealed_v1(&bytes, "V1 annotations");
        let pmi = &result.ir().model.pmi;
        let presentations = pmi
            .iter()
            .filter_map(|annotation| match &annotation.definition {
                PmiDefinition::Presentation(presentation) => Some(presentation),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(presentations.len(), 5, "{:?}", result.report());
        assert!(presentations.iter().any(|shown| {
            matches!(shown.form, Some(PresentationForm::Note))
                && shown.text.as_deref() == Some("text")
        }));
        assert!(presentations.iter().any(|shown| matches!(
            &shown.form,
            Some(PresentationForm::Leader { path })
                if path.iter().map(|point| point.get()).eq([[0.0, 0.0], [1.0, 2.0]])
        )));
        let nominals = pmi
            .iter()
            .filter_map(|annotation| match &annotation.definition {
                PmiDefinition::Dimension(dimension) => Some(dimension.literal_nominal()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(nominals.len(), 3);
        for (value, quantity) in [
            (2.0, PmiQuantity::Length),
            (0.5, PmiQuantity::Angle),
            (1.0, PmiQuantity::Length),
        ] {
            assert!(
                nominals.contains(&PmiValue::new(value, quantity)),
                "{value}: {nominals:?}"
            );
        }
        let report = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model");
        assert!(report.is_ok(), "{report:?}");
    }

    #[test]
    fn v1_closed_free_curve_is_an_edge_without_vertices() {
        let mut data = archive(&[]);
        data.extend(legacy_curve_of(&[rational_spline(
            1,
            &[0.0, 0.0, 1.0, 1.0],
            &[
                ([0.0, 0.0, 0.0], 1.0),
                ([2.0, 0.0, 0.0], 1.0),
                ([0.0, 0.0, 0.0], 1.0),
            ],
        )]));
        let result = sealed_v1(&data, "a closed V1 curve");
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.edges.len(), 1);
        assert!(geometry.edges[0].ends.is_none());
        assert!(geometry.vertices.is_empty());
    }

    #[test]
    fn v1_unknown_units_keep_the_geometry_and_charge_the_assumption() {
        for stated in [Some((1_i32, 255_i32)), Some((1, 26)), Some((2, 4)), None] {
            let units = stated.map_or_else(Vec::new, |(version, unit)| unit_record(version, unit));
            let points = archive(&[[1.0, 2.0, 3.0]]);
            let body = archive(&[]).len();
            let data = [&points[..body], &units, &points[body..]].concat();
            let result = sealed_v1(&data, "a V1 file with unknown units");
            assert_eq!(result.ir().geometry.points.len(), 1, "{stated:?}");
            assert!(
                result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == RhinoLossCode::GeometryLengthUnitAssumed.kind()),
                "{stated:?}: {:?}",
                result.report().losses
            );
        }
    }

    struct BrepVersionField(i32);

    impl serde::Serialize for BrepVersionField {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            super::serialize_brep_version(self.0, serializer)
        }
    }

    #[test]
    fn brep_version_projection_emits_the_documented_keys_in_order() {
        let json = json::to_string(&BrepVersionField(3)).expect("brep version serialize");
        assert_eq!(json, "{\"wire_version\":3,\"version\":3}");
    }

    #[test]
    fn v1_duplicate_unit_records_take_last_and_report_duplicate_resolved() {
        let first = unit_record(1, 2); // millimetres
        let second = unit_record(1, 4); // metres (scale 1000)
        let points = archive(&[[1.0, 2.0, 3.0]]);
        let header_len = archive(&[]).len();
        let data = [
            &points[..header_len],
            &first,
            &second,
            &points[header_len..],
        ]
        .concat();
        let result = sealed_v1(&data, "a V1 file with duplicate unit records");
        let point = result.ir().geometry.points[0].position().get();
        assert_eq!(point.x, 1000.0, "last unit record (metres) must win");
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == RhinoLossCode::DuplicateRecordResolved.kind()),
            "expected DuplicateRecordResolved for duplicate unit records: {:?}",
            result.report().losses
        );
    }
}
