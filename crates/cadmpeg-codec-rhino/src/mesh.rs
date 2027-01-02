// SPDX-License-Identifier: Apache-2.0
//! Bounded `ON_Mesh` decoding.
//!
//! Mesh channel kinds are codec-owned and their payloads are little-endian:
//! [`CHANNEL_UV`] is two `f32`, [`CHANNEL_COLOR`] is four direct `ON_Color`
//! bytes in memory order, [`CHANNEL_SURFACE_PARAMETERS`] is two `f64`,
//! [`CHANNEL_CURVATURE`] is two `f64`, and [`CHANNEL_NGON_GROUP`] is the
//! retained native grouping record. Channel data is never unit-scaled.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use std::borrow::Cow;
use std::ops::Range;

use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeContext, DecodePolicy, ExpandSpec, View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteBinary32;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{Tessellation, TessellationChannel};
use sha1::{Digest, Sha1};

use crate::chunks::{
    chunk_at, verify_checksum, ArchiveVersion, BoundedReader, ChecksumStatus, FramingError,
};
use crate::class_wrapper::{userdata_records, ClassUserdata, UserdataDescriptor, UserdataSource};
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::settings::MillimeterScale;
use crate::subd::MeshProxyFingerprint;
use crate::wire::{uuid, Uuid};

const EPS_MESH_SYNCHRONIZATION_OK_E6: f64 = 1.0e-6;

#[derive(Debug, Clone, Copy)]
pub(crate) struct MeshExpand<'a> {
    ctx: &'a DecodeContext<'a>,
    root: View<'a>,
}

impl<'a> MeshExpand<'a> {
    pub(crate) fn new(ctx: &'a DecodeContext<'a>, root: View<'a>) -> Self {
        Self { ctx, root }
    }

    pub(crate) fn data(self) -> &'a [u8] {
        self.root.window()
    }

    pub(crate) fn root(self) -> View<'a> {
        self.root
    }

    pub(crate) fn ctx(self) -> &'a DecodeContext<'a> {
        self.ctx
    }
}

fn expansion_refused(offset: usize, refusal: CodecError) -> GeometryError {
    match refusal {
        resource @ CodecError::ResourceLimit(_) => GeometryError::Codec(resource),
        other => error(offset, format!("mesh buffer expansion refused: {other}")),
    }
}

pub(crate) const ON_MESH: Uuid = Uuid::from_canonical([
    0x4e, 0xd7, 0xd4, 0xe4, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const V5_MESH_DOUBLE_VERTICES: Uuid = Uuid::from_canonical([
    0x17, 0xf2, 0x4e, 0x75, 0x21, 0xbe, 0x4a, 0x7b, 0x9f, 0x3d, 0x7f, 0x85, 0x22, 0x52, 0x47, 0xe3,
]);
pub(crate) const V4V5_MESH_NGON_USERDATA: Uuid = Uuid::from_canonical([
    0x31, 0xf5, 0x5a, 0xa3, 0x71, 0xfb, 0x49, 0xf5, 0xa9, 0x75, 0x75, 0x75, 0x84, 0xd9, 0x37, 0xff,
]);
pub(crate) const TT_MAPPING_MESH_INFO_USERDATA: Uuid = Uuid::from_canonical([
    0x17, 0x06, 0xad, 0xc5, 0x52, 0xbf, 0x4b, 0xe2, 0x84, 0x02, 0x45, 0x01, 0xeb, 0x2a, 0xe6, 0x75,
]);
pub(crate) const TT_RENDER_MESH_INFO_USERDATA: Uuid = Uuid::from_canonical([
    0x49, 0x60, 0xa0, 0x46, 0x82, 0x01, 0x4f, 0x0f, 0x8f, 0x22, 0xfc, 0xb6, 0xf9, 0x1c, 0x76, 0x5d,
]);
/// The manifold, oriented, and solid bytes of a minor-5 mesh.
const MESH_STATE_CACHE_BYTES: usize = 3;
const OPENNURBS4: Uuid = Uuid::from_canonical([
    0x17, 0xb3, 0xec, 0xda, 0x17, 0xba, 0x4e, 0x45, 0x9e, 0x67, 0xa2, 0xb8, 0xd9, 0xbe, 0x52, 0x0d,
]);
pub(crate) const CHANNEL_UV: &str = "rhino:uv";
pub(crate) const CHANNEL_COLOR: &str = "rhino:color";
pub(crate) const CHANNEL_SURFACE_PARAMETERS: &str = "rhino:surface-parameters";
pub(crate) const CHANNEL_CURVATURE: &str = "rhino:curvature";
// resource-cap: MAX_MESH_COUNT = 2
pub(crate) const MAX_MESH_COUNT: usize = 1 << 24;
// resource-cap: MAX_MESH_NGONS = 2
const MAX_MESH_NGONS: usize = 1 << 20;
// resource-cap: MAX_MESH_NGON_CORNERS = 2
const MAX_MESH_NGON_CORNERS: usize = 100_000;
// resource-cap: MAX_MESH_FACE_SOURCE_IDS = 2
const MAX_MESH_FACE_SOURCE_IDS: usize = 1 << 24;
// resource-cap: MAX_BUFFER_OUTPUT = 2
const MAX_BUFFER_OUTPUT: usize = 256 * 1024 * 1024;
// resource-cap: MAX_DOCUMENT_BUFFER_OUTPUT = 4
const MAX_DOCUMENT_BUFFER_OUTPUT: usize = 256 * 1024 * 1024;

pub(crate) fn admit_within(used: usize, amount: usize, limit: usize) -> Option<usize> {
    used.checked_add(amount).filter(|total| *total <= limit)
}

#[derive(Debug, Clone)]
pub(crate) struct MeshBudget {
    used: usize,
    limit: usize,
}

impl MeshBudget {
    pub(crate) fn new() -> Self {
        Self {
            used: 0,
            limit: MAX_DOCUMENT_BUFFER_OUTPUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_limit(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        self.used
    }

    fn admit(&self, bytes: usize) -> Option<usize> {
        admit_within(self.used, bytes, self.limit)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DecodedMesh {
    pub(crate) tessellation: Tessellation,
    pub(crate) warnings: Diagnostics,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) ngon_count: usize,
    pub(crate) quad_count: usize,
    pub(crate) proxy_fingerprint: Option<MeshProxyFingerprint>,
}

impl DecodedMesh {
    /// The field of the tessellation that the decoder computes. It splits each
    /// stored quad into two triangles.
    pub(crate) fn computed_field(&self) -> Option<FieldName> {
        (self.quad_count != 0).then_some(cadmpeg_ir::field_name!("mesh.triangles"))
    }
}

pub(crate) struct MeshDecodeOptions<'a> {
    pub(crate) writer_version: Option<i64>,
    pub(crate) association: Option<cadmpeg_ir::SourceObjectAssociation>,
    pub(crate) id: MeshId,
    pub(crate) scale: MillimeterScale,
    pub(crate) userdata: &'a [UserdataDescriptor],
}

pub(crate) enum MeshId {
    Ready(cadmpeg_ir::ids::TessellationId),
    ExtrusionCache(usize),
    V5ExtrusionCache(usize),
}

impl MeshId {
    fn into_tessellation_id(self) -> Result<cadmpeg_ir::ids::TessellationId, CodecError> {
        match self {
            Self::Ready(id) => Ok(id),
            Self::ExtrusionCache(index) => {
                cadmpeg_ir::ids::TessellationId::mint(format!("rhino:extrusion:mesh-cache#{index}"))
                    .map_err(|error| CodecError::Malformed(error.to_string()))
            }
            Self::V5ExtrusionCache(index) => cadmpeg_ir::ids::TessellationId::mint(format!(
                "rhino:extrusion:v5-mesh-cache#{index}"
            ))
            .map_err(|error| CodecError::Malformed(error.to_string())),
        }
    }
}

#[derive(Default)]
struct MeshChannels {
    vertices: Vec<[FiniteBinary32; 3]>,
    vertices_offset: usize,
    normals: Option<Vec<FiniteVector3>>,
    channels: Vec<TessellationChannel>,
    warnings: Diagnostics,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

pub(crate) fn supported_class(uuid: Uuid) -> bool {
    uuid == ON_MESH
}

pub(crate) fn decode(
    expand: MeshExpand<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    options: MeshDecodeOptions<'_>,
    document_budget: &mut MeshBudget,
) -> Result<DecodedMesh, GeometryError> {
    let MeshDecodeOptions {
        writer_version,
        association,
        id,
        scale,
        userdata,
    } = options;
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let mut decoded = MeshChannels::default();
    let version_offset = reader.position();
    let version = reader.u8()?;
    let major = version >> 4;
    let minor = version & 0x0f;
    if major == 2 || major == 0 || major > 3 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported ON_Mesh major",
        ));
    }
    if major == 3 && archive == ArchiveVersion::V5 && minor > 5 {
        return Err(GeometryError::unsupported(
            version_offset,
            "mesh minor is newer than the V5 writer band",
        ));
    }
    let vertex_count = count(&mut reader, MAX_MESH_COUNT)?;
    let face_count = count(&mut reader, MAX_MESH_COUNT)?;
    for _ in 0..4 {
        interval(&mut reader)?;
    }
    reader.f64()?;
    reader.f64()?;
    for _ in 0..16 {
        reader.f32()?;
    }
    reader.i32()?;
    let parameters_offset = reader.position();
    let parameters_present = reader.u8()?;
    if parameters_present > 1 {
        return Err(error(parameters_offset, "invalid mesh-parameters presence"));
    }
    if parameters_present != 0 {
        consume_optional_chunk(
            &mut reader,
            archive,
            &mut decoded.warnings,
            "mesh parameters",
        )?;
    }
    for _ in 0..4 {
        let present_offset = reader.position();
        let present = reader.u8()?;
        if present > 1 {
            return Err(error(present_offset, "invalid curvature-stat presence"));
        }
        if present != 0 {
            consume_optional_chunk(
                &mut reader,
                archive,
                &mut decoded.warnings,
                "mesh curvature statistics",
            )?;
        }
    }
    let faces = read_faces(&mut reader, vertex_count, face_count)?;
    let mut ngon_count = 0;
    if major == 1 {
        read_raw_channels(
            expand.ctx(),
            &mut reader,
            vertex_count,
            &mut decoded.vertices,
            &mut decoded.normals,
            &mut decoded.channels,
            &mut decoded.warnings,
        )?;
    } else {
        read_compressed_channels(
            expand,
            &mut reader,
            vertex_count,
            &mut decoded,
            document_budget,
            archive,
        )?;
    }
    if minor >= 2 {
        reader.i32()?;
    }
    if major == 3 && minor >= 3 {
        let _mapping_id = uuid(&mut reader)?;
        let expected_surface = vertex_count
            .checked_mul(16)
            .ok_or_else(|| error(reader.position(), "surface parameters size overflow"))?;
        let surface = read_buffer(
            expand,
            &mut reader,
            MeshBufferSpec {
                expected: expected_surface,
                name: "surface parameters",
            },
            &mut decoded.warnings,
            document_budget,
            archive,
        )?;
        if let Some(bytes) = surface {
            decoded
                .channels
                .push(channel(CHANNEL_SURFACE_PARAMETERS, 16, bytes.into_owned())?);
        }
    }
    let post_2006_fields =
        major == 3 && minor >= 4 && writer_version.is_some_and(|version| version >= 200_606_010);
    if post_2006_fields {
        read_mapping_tag(&mut reader, archive, &mut decoded.warnings)?;
        if minor >= 5 {
            // The manifold, oriented, and solid states of the mesh: a cache of
            // its face list, which a reader computes again where one is unset.
            reader.skip(MESH_STATE_CACHE_BYTES)?;
        }
        if minor >= 6 && reader.bool_with_writer_version(writer_version)? {
            ngon_count = read_ngons(
                &mut reader,
                archive,
                vertex_count,
                face_count,
                &mut decoded.warnings,
            )?
            .unwrap_or_default();
        }
    }
    let mut double_vertices = None;
    if post_2006_fields {
        if minor >= 7 && reader.bool_with_writer_version(writer_version)? {
            let (count, bytes) = read_double_chunk(
                expand,
                &mut reader,
                archive,
                &mut decoded.warnings,
                vertex_count,
                document_budget,
            )?;
            if count == vertex_count {
                if let Some(bytes) = bytes {
                    let values = parse_f64_points(&bytes)?;
                    let mut finite = Vec::new();
                    let mut valid = true;
                    for point in &values {
                        if let Some(point) =
                            FinitePoint3::new(Point3::new(point[0], point[1], point[2]))
                        {
                            finite.push(point);
                        } else {
                            valid = false;
                            break;
                        }
                    }
                    if let Some(finite) = valid
                        .then_some(finite)
                        .filter(|_| synchronization_ok(&values, &decoded.vertices))
                    {
                        double_vertices = Some(finite);
                    } else {
                        decoded.warnings.push_coded(
                            crate::loss::RhinoLossCode::RedundantFieldRepaired,
                            format_args!("double vertices rejected; using float vertices"),
                        );
                    }
                }
            } else {
                decoded.warnings.push_coded(
                    crate::loss::RhinoLossCode::RedundantFieldRepaired,
                    format_args!(
                        "redundant mesh double vertex count mismatch; using float vertices"
                    ),
                );
            }
        }
        if minor >= 8 {
            for _ in 0..6 {
                reader.f64()?;
            }
        }
    }
    if ngon_count == 0 {
        if let Some(note) = crate::class_wrapper::repeated_userdata(
            userdata,
            V4V5_MESH_NGON_USERDATA,
            UserdataSource::StatedOrNone(OPENNURBS4),
            "mesh object",
            "first serialized record wins",
        ) {
            decoded.losses.push(note);
        }
        if let Some(extra) = userdata_records(
            userdata,
            V4V5_MESH_NGON_USERDATA,
            V4V5_MESH_NGON_USERDATA,
            UserdataSource::StatedOrNone(OPENNURBS4),
        )
        .next()
        {
            match decoded.warnings.optional(
                read_v4v5_ngon_userdata(data, extra, archive, vertex_count, face_count),
                None,
                format_args!(
                    "V4/V5 mesh n-gon userdata at offset {} was dropped",
                    extra.range.start
                ),
            )? {
                Some(Some(count)) => ngon_count = count,
                Some(None) => decoded.warnings.push(format_args!(
                    "V4/V5 mesh n-gon userdata at offset {} was rejected; grouping omitted",
                    extra.range.start
                )),
                None => {}
            }
        }
    }
    if major == 3 && minor >= 4 && !post_2006_fields {
        let dropped = reader.skip_remaining()?;
        if dropped != 0 && writer_version.is_none() {
            decoded.losses.push(crate::loss::RhinoLossCode::SourceWriterStampUnverified.note(format_args!("ON_Mesh dropped {dropped} bytes of post-2006 fields (mapping tag, n-gons, double-precision vertices) because the archive has no writer-version stamp")));
        }
    }
    let skipped = reader.skip_remaining()?;
    if skipped != 0 {
        decoded
            .warnings
            .push(format_args!("ON_Mesh skipped {skipped} trailing bytes"));
    }
    if double_vertices.is_none() {
        if let Some(note) = crate::class_wrapper::repeated_userdata(
            userdata,
            V5_MESH_DOUBLE_VERTICES,
            UserdataSource::Any,
            "mesh object",
            "first serialized record wins",
        ) {
            decoded.losses.push(note);
        }
        if let Some(extra) = userdata_records(
            userdata,
            V5_MESH_DOUBLE_VERTICES,
            V5_MESH_DOUBLE_VERTICES,
            UserdataSource::Any,
        )
        .next()
        {
            match decoded.warnings.optional(
                read_v5_double_vertices(data, extra, archive, &decoded.vertices),
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                format_args!(
                    "redundant V5 mesh double-precision userdata at offset {} was dropped",
                    extra.range.start
                ),
            )? {
                Some(Some(values)) => double_vertices = Some(values),
                Some(None) => decoded.warnings.push_coded(crate::loss::RhinoLossCode::RedundantFieldRepaired, format_args!(
                    "redundant V5 mesh double-precision userdata at offset {} was rejected; using float vertices",
                    extra.range.start
                )),
                None => {}
            }
        }
    }
    for (class, label, mapping) in [
        (
            TT_MAPPING_MESH_INFO_USERDATA,
            "CTtMappingMeshInfoUserData",
            true,
        ),
        (
            TT_RENDER_MESH_INFO_USERDATA,
            "CTtRenderMeshInfoUserData",
            false,
        ),
    ] {
        for extra in userdata_records(userdata, class, class, UserdataSource::Any) {
            if let Err(error) =
                parse_mesh_correspondence_userdata(data, extra.payload_range.clone(), mapping)
            {
                decoded.warnings.push(format_args!(
                    "{label} userdata at offset {} could not be transferred: {error}",
                    extra.range.start
                ));
            }
        }
    }

    let proxy_fingerprint = if userdata_records(
        userdata,
        crate::subd::SUBD_MESH_PROXY_USERDATA,
        crate::subd::SUBD_MESH_PROXY_USERDATA,
        UserdataSource::Any,
    )
    .next()
    .is_some()
    {
        Some(native_proxy_fingerprint(&faces, &decoded.vertices))
    } else {
        None
    };
    let mut vertices = Vec::new();
    let mut append = |point: [f64; 3], offset: usize| -> Result<(), GeometryError> {
        vertices.push(FinitePoint3::from_coordinates(
            crate::settings::scaled_coordinate(point[0], scale).map_err(|unscaled| {
                unscaled.charge(error(offset, "scaled mesh vertex is invalid"))
            })?,
            crate::settings::scaled_coordinate(point[1], scale).map_err(|unscaled| {
                unscaled.charge(error(offset, "scaled mesh vertex is invalid"))
            })?,
            crate::settings::scaled_coordinate(point[2], scale).map_err(|unscaled| {
                unscaled.charge(error(offset, "scaled mesh vertex is invalid"))
            })?,
        ));
        Ok(())
    };
    if let Some(double_vertices) = double_vertices {
        for point in double_vertices {
            let point = point.get();
            append([point.x, point.y, point.z], range.start)?;
        }
    } else {
        for point in decoded.vertices {
            append(
                point.map(|value| f64::from(value.get())),
                decoded.vertices_offset,
            )?;
        }
    }
    let quad_count = quad_face_count(&faces);
    let (triangles, dropped_faces) = triangulate_faces(&faces, &vertices, FinitePoint3::get)?;
    if dropped_faces != 0 {
        decoded.warnings.push_coded(
            crate::loss::RhinoLossCode::ObjectDecodeDiagnostic,
            format_args!(
                "{dropped_faces} degenerate mesh face(s) with fewer than three distinct vertices dropped"
            ),
        );
    }
    let id = id.into_tessellation_id()?;
    Ok(DecodedMesh {
        tessellation: Tessellation::from_parts(
            id,
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vertices,
                triangles,
                decoded.normals,
            )
            .map_err(|lanes| error(reader.position(), lanes.to_string()))?,
            decoded.channels,
        )
        .map_err(|err| error(reader.position(), err.to_string()))?
        .with_source_object(association),
        warnings: decoded.warnings,
        losses: decoded.losses,
        ngon_count,
        quad_count,
        proxy_fingerprint,
    })
}

fn parse_mesh_correspondence_userdata(
    data: &[u8],
    payload_range: Range<usize>,
    mapping: bool,
) -> Result<(), GeometryError> {
    let mut reader = BoundedReader::new(data, payload_range.start, payload_range.end)?;
    let version = reader.i32()?;
    if version != 1 {
        return Err(GeometryError::unsupported(
            payload_range.start,
            "mesh correspondence userdata version is unsupported",
        ));
    }
    reader.i32()?;
    for _ in 0..30 {
        reader.f64()?;
    }
    if mapping {
        let count = reader.checked_count(4, MAX_MESH_FACE_SOURCE_IDS)?;
        let byte_count = count.checked_mul(4).ok_or_else(|| {
            error(
                reader.position(),
                "mesh correspondence face-source size overflow",
            )
        })?;
        reader.take(byte_count)?;
    } else {
        reader.i32()?;
    }
    reader.skip_remaining()?;
    Ok(())
}

pub(crate) fn native_proxy_fingerprint(
    faces: &[[u32; 4]],
    vertices: &[[FiniteBinary32; 3]],
) -> MeshProxyFingerprint {
    let mut face_digest = Sha1::new();
    for face in faces {
        for index in face {
            face_digest.update(index.to_ne_bytes());
        }
    }
    let mut vertex_digest = Sha1::new();
    for vertex in vertices {
        for coordinate in vertex {
            vertex_digest.update(coordinate.get().to_ne_bytes());
        }
    }
    MeshProxyFingerprint {
        face_count: faces.len(),
        vertex_count: vertices.len(),
        face_sha1: face_digest.finalize().into(),
        vertex_sha1: vertex_digest.finalize().into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceIndexWidth {
    One,
    Two,
    Four,
}

impl FaceIndexWidth {
    pub(crate) fn bytes(self) -> usize {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Four => 4,
        }
    }

    fn from_value(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::One),
            2 => Some(Self::Two),
            4 => Some(Self::Four),
            _ => None,
        }
    }
}

fn read_faces(
    reader: &mut BoundedReader<'_>,
    vertices: usize,
    faces: usize,
) -> Result<Vec<[u32; 4]>, GeometryError> {
    let width_offset = reader.position();
    let width = FaceIndexWidth::from_value(reader.i32()?)
        .ok_or_else(|| error(width_offset, "invalid mesh face index width"))?;
    let bytes = faces
        .checked_mul(4)
        .and_then(|value| value.checked_mul(width.bytes()))
        .ok_or_else(|| error(reader.position(), "mesh face byte count overflow"))?;
    let raw = reader.take(bytes)?;
    let mut result = Vec::new();
    for face in 0..faces {
        let mut indices = [0_u32; 4];
        for (slot, index) in indices.iter_mut().enumerate() {
            let offset = face
                .checked_mul(4)
                .and_then(|base| base.checked_add(slot))
                .and_then(|elem| elem.checked_mul(width.bytes()))
                .ok_or_else(|| error(reader.position(), "mesh face byte offset overflow"))?;
            let Some(value) = face_index(raw, offset, width) else {
                return Err(error(
                    reader.position(),
                    format!("mesh face index payload is truncated at offset {offset}"),
                ));
            };
            *index = value;
            if (usize::try_from(*index).map_err(|_| {
                GeometryError::unpositioned("mesh count or index exceeds address space")
            })?) >= vertices
            {
                return Err(error(reader.position(), "mesh face index out of range"));
            }
        }
        result.push(indices);
    }
    Ok(result)
}

pub(crate) fn triangulate_faces<P: Copy>(
    faces: &[[u32; 4]],
    vertices: &[P],
    point: impl Fn(P) -> Point3,
) -> Result<(Vec<[u32; 3]>, usize), GeometryError> {
    let mut triangles = Vec::new();
    let mut dropped = 0_usize;
    let mut cuts = Vec::new();
    for face in faces {
        let distinct = unique_face_vertices(face);
        if distinct == 3 {
            let mut unique = [0_u32; 3];
            let mut count = 0_usize;
            for index in face {
                if unique[..count].contains(index) {
                    continue;
                }
                if let Some(slot) = unique.get_mut(count) {
                    *slot = *index;
                    count = count
                        .checked_add(1)
                        .ok_or_else(|| GeometryError::unpositioned("mesh face index overflow"))?;
                }
            }
            triangles.push([unique[0], unique[1], unique[2]]);
        } else if distinct == 4 {
            let mut corners = [Point3::new(0.0, 0.0, 0.0); 4];
            for (corner, &index) in corners.iter_mut().zip(face) {
                *corner = point(
                    vertices[usize::try_from(index).map_err(|_| {
                        GeometryError::unpositioned("mesh count or index exceeds address space")
                    })?],
                );
            }
            // The shorter diagonal cuts the quad, unless a triangle then lies
            // outside the outline.
            let start =
                usize::from(corners[0].distance(corners[2]) > corners[1].distance(corners[3]));
            corners.rotate_left(start);
            cuts.clear();
            cadmpeg_tessellate::polygon(&corners, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut cuts);
            if cuts != [[0, 1, 2], [0, 2, 3]] {
                let mut turned = *face;
                turned.rotate_left(start);
                triangles.extend(cuts.iter().map(|cut| cut.map(|at| turned[at])));
            } else if start == 0 {
                triangles.extend([[face[0], face[1], face[2]], [face[0], face[2], face[3]]]);
            } else {
                triangles.extend([[face[0], face[1], face[3]], [face[1], face[2], face[3]]]);
            }
        } else {
            dropped = dropped
                .checked_add(1)
                .ok_or_else(|| GeometryError::unpositioned("dropped face count overflow"))?;
        }
    }
    Ok((triangles, dropped))
}

fn quad_face_count(faces: &[[u32; 4]]) -> usize {
    faces
        .iter()
        .filter(|face| unique_face_vertices(face) == 4)
        .count()
}

fn unique_face_vertices(face: &[u32; 4]) -> usize {
    let mut unique = [0_u32; 4];
    let mut count = 0_usize;
    for index in face {
        if unique[..count].contains(index) {
            continue;
        }
        if let Some(slot) = unique.get_mut(count) {
            *slot = *index;
            if let Some(next) = count.checked_add(1) {
                count = next;
            }
        }
    }
    count
}

fn face_index(raw: &[u8], offset: usize, width: FaceIndexWidth) -> Option<u32> {
    match width {
        FaceIndexWidth::One => raw.get(offset).copied().map(u32::from),
        FaceIndexWidth::Two => View::u16_le_at(raw, offset).map(u32::from),
        FaceIndexWidth::Four => View::u32_le_at(raw, offset),
    }
}

fn read_raw_channels(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    vertices: usize,
    points: &mut Vec<[FiniteBinary32; 3]>,
    normals: &mut Option<Vec<FiniteVector3>>,
    channels: &mut Vec<TessellationChannel>,
    warnings: &mut Diagnostics,
) -> Result<(), GeometryError> {
    let vertex_bytes = read_counted_raw(reader, vertices, 12, "vertices", warnings)?;
    if let Some(bytes) = vertex_bytes {
        *points = parse_f32_points(bytes)?;
    }
    let normal_bytes = read_counted_raw(reader, vertices, 12, "normals", warnings)?;
    if let Some(bytes) = normal_bytes {
        *normals = warnings.optional(parse_f32_vectors(bytes), None, "normals channel dropped")?;
    }
    let uv = read_counted_raw(reader, vertices, 8, "UV", warnings)?;
    if let Some(bytes) = uv {
        channels.push(channel(CHANNEL_UV, 8, retained_channel(ctx, bytes)?)?);
    }
    let curvature = read_counted_raw(reader, vertices, 16, "curvature", warnings)?;
    if let Some(bytes) = curvature {
        channels.push(channel(
            CHANNEL_CURVATURE,
            16,
            retained_channel(ctx, bytes)?,
        )?);
    }
    let colors = read_counted_raw(reader, vertices, 4, "colors", warnings)?;
    if let Some(bytes) = colors {
        channels.push(channel(CHANNEL_COLOR, 4, retained_channel(ctx, bytes)?)?);
    }
    if points.len() != vertices {
        return Err(error(reader.position(), "mesh vertex channel is required"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum MeshChannelAction {
    Vertices,
    Normals,
    Raw(&'static str),
}

#[derive(Clone, Copy)]
struct MeshChannelSpec {
    name: &'static str,
    item_size: u32,
    action: MeshChannelAction,
}

impl MeshChannelSpec {
    const ALL: [Self; 5] = [
        Self {
            name: "vertices",
            item_size: 12,
            action: MeshChannelAction::Vertices,
        },
        Self {
            name: "normals",
            item_size: 12,
            action: MeshChannelAction::Normals,
        },
        Self {
            name: "UV",
            item_size: 8,
            action: MeshChannelAction::Raw(CHANNEL_UV),
        },
        Self {
            name: "curvature",
            item_size: 16,
            action: MeshChannelAction::Raw(CHANNEL_CURVATURE),
        },
        Self {
            name: "colors",
            item_size: 4,
            action: MeshChannelAction::Raw(CHANNEL_COLOR),
        },
    ];
}

fn read_compressed_channels(
    expand: MeshExpand<'_>,
    reader: &mut BoundedReader<'_>,
    vertices: usize,
    decoded: &mut MeshChannels,
    document_budget: &mut MeshBudget,
    archive: ArchiveVersion,
) -> Result<(), GeometryError> {
    for spec in MeshChannelSpec::ALL {
        let item_bytes = usize::try_from(spec.item_size).map_err(|_| {
            GeometryError::unpositioned("mesh count or index exceeds address space")
        })?;
        let expected = vertices
            .checked_mul(item_bytes)
            .ok_or_else(|| error(reader.position(), "mesh channel size overflow"))?;
        let buffer_offset = reader.position();
        let bytes = read_buffer(
            expand,
            reader,
            MeshBufferSpec {
                expected,
                name: spec.name,
            },
            &mut decoded.warnings,
            document_budget,
            archive,
        )?;
        let Some(bytes) = bytes else { continue };
        match spec.action {
            MeshChannelAction::Vertices => {
                decoded.vertices_offset = buffer_offset;
                decoded.vertices = parse_f32_points(&bytes)?;
            }
            MeshChannelAction::Normals => {
                decoded.normals = decoded.warnings.optional(
                    parse_f32_vectors(&bytes),
                    None,
                    "normals channel dropped",
                )?;
            }
            MeshChannelAction::Raw(kind) => {
                decoded.channels.push(channel(
                    kind,
                    spec.item_size,
                    retained_channel(expand.ctx(), &bytes)?,
                )?);
            }
        }
    }
    if decoded.vertices.len() != vertices {
        return Err(error(reader.position(), "mesh vertex channel is required"));
    }
    Ok(())
}

fn read_counted_raw<'a>(
    reader: &mut BoundedReader<'a>,
    vertices: usize,
    item_size: usize,
    name: &str,
    warnings: &mut Diagnostics,
) -> Result<Option<&'a [u8]>, GeometryError> {
    let count = reader.i32()?;
    if count < 0 {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!("redundant mesh {name} channel has a negative count; channel dropped"),
        );
        return Ok(None);
    }
    if count == 0 {
        return Ok(None);
    }
    let bytes = (usize::try_from(count)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?)
    .checked_mul(item_size)
    .ok_or_else(|| error(reader.position(), "mesh channel byte count overflow"))?;
    let data = reader.take(bytes)?;
    if usize::try_from(count)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?
        != vertices
    {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!("redundant mesh {name} channel count mismatch; channel dropped"),
        );
        return Ok(None);
    }
    Ok(Some(data))
}

#[derive(Clone, Copy)]
struct MeshBufferSpec<'a> {
    expected: usize,
    name: &'a str,
}

pub(crate) fn read_compressed_buffer<'a>(
    expand: MeshExpand<'a>,
    reader: &mut BoundedReader<'_>,
    name: &str,
    warnings: &mut Diagnostics,
    document_budget: &mut MeshBudget,
    archive: ArchiveVersion,
) -> Result<Option<Cow<'a, [u8]>>, GeometryError> {
    let declared_offset = reader.position();
    let declared = usize::try_from(reader.u32()?)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?;
    if declared == 0 {
        return Ok(None);
    }
    if declared > MAX_BUFFER_OUTPUT {
        return Err(error(declared_offset, format!("invalid {name} size")));
    }
    let Some(admitted_document_bytes) = document_budget.admit(declared) else {
        return Err(error(
            declared_offset,
            "document mesh buffer budget exceeded (MAX_DOCUMENT_BUFFER_OUTPUT)",
        ));
    };
    let crc = reader.u32()?;
    let method_offset = reader.position();
    let method = reader.u8()?;
    let (bytes, consumed): (Cow<'a, [u8]>, usize) = match method {
        0 => {
            let mut input = reader.unread()?;
            let stored = input.take(declared)?.to_vec();
            document_budget.used = admitted_document_bytes;
            (Cow::Owned(stored), declared)
        }
        1 => {
            let chunk = crate::chunks::anonymous_chunk(
                reader,
                archive,
                "compressed buffer is not anonymous",
            )?;
            let source = expand
                .root
                .child(chunk.body().start, chunk.body().end)
                .ok_or_else(|| {
                    error(
                        chunk.body().start,
                        "compressed buffer body escapes the root view",
                    )
                })?;
            let body = reader
                .backing_bytes()
                .get(chunk.body().start..chunk.body().end)
                .ok_or_else(|| {
                    error(
                        chunk.body().start,
                        "compressed buffer body escapes the archive bytes",
                    )
                })?;
            if source.window() != body {
                return Err(error(
                    chunk.body().start,
                    format!(
                        "expansion source window of {} bytes does not alias \
                         the {} byte compressed chunk body",
                        source.window().len(),
                        body.len()
                    ),
                ));
            }

            let view = inflate(expand, source, declared)?;
            document_budget.used = admitted_document_bytes;
            crate::chunks::warn_checksum(
                reader.backing_bytes(),
                &chunk,
                &[],
                &format!("{name} compressed chunk"),
                warnings,
            )?;
            let consumed = chunk
                .next_offset()
                .checked_sub(reader.position())
                .ok_or_else(|| error(reader.position(), "compressed buffer overran parent"))?;
            (Cow::Borrowed(view.window()), consumed)
        }
        _ => {
            return Err(error(method_offset, "unknown compressed-buffer method"));
        }
    };
    reader.skip(consumed)?;
    if crc32fast::hash(&bytes) != crc {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{name} compressed-buffer CRC mismatch"),
        );
    }
    Ok(Some(bytes))
}

fn read_buffer<'a>(
    expand: MeshExpand<'a>,
    reader: &mut BoundedReader<'_>,
    spec: MeshBufferSpec<'_>,
    warnings: &mut Diagnostics,
    document_budget: &mut MeshBudget,
    archive: ArchiveVersion,
) -> Result<Option<Cow<'a, [u8]>>, GeometryError> {
    let MeshBufferSpec { expected, name } = spec;
    let Some(bytes) =
        read_compressed_buffer(expand, reader, name, warnings, document_budget, archive)?
    else {
        return Ok(None);
    };
    if bytes.len() != expected {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!("redundant mesh {name} compressed-buffer size mismatch; channel dropped"),
        );
        return Ok(None);
    }
    Ok(Some(bytes))
}

pub(crate) fn fuzz_buffer(data: &[u8]) {
    let Some(expected) = View::u16_le_at(data, 0).map(usize::from) else {
        return;
    };
    let Ok(mut reader) = BoundedReader::new(data, 2, data.len()) else {
        return;
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let Ok((ctx, root)) = DecodeContext::from_root_bytes(data, &arena, &policy) else {
        return;
    };
    let expand = MeshExpand::new(&ctx, root);
    let mut warnings = Diagnostics::new();
    let mut document_budget = MeshBudget::new();
    let _probe = read_buffer(
        expand,
        &mut reader,
        MeshBufferSpec {
            expected,
            name: "fuzz",
        },
        &mut warnings,
        &mut document_budget,
        ArchiveVersion::V8,
    );
}

fn inflate<'a>(
    expand: MeshExpand<'a>,
    source: View<'_>,
    expected: usize,
) -> Result<View<'a>, GeometryError> {
    use cadmpeg_container::compression::ExactZlibError;

    let base = source.start();
    cadmpeg_container::compression::inflate_zlib_exact(
        expand.ctx(),
        source,
        ExpandSpec::Exact(cadmpeg_core::decode::u64_from_index(expected)),
    )
    .map_err(|failure| match failure {
        ExactZlibError::Member(refusal) => expansion_refused(base, refusal),
        ExactZlibError::Trailing { actual, .. } => match base.checked_add(actual) {
            Some(offset) => error(offset, "zlib chunk has trailing bytes"),
            None => error(base, "zlib chunk offset overflow"),
        },
    })
}

fn read_sidecar_chunk<T>(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
    warnings: &mut Diagnostics,
    read: impl FnOnce(&mut BoundedReader<'_>, i32) -> Result<T, GeometryError>,
) -> Result<Option<T>, GeometryError> {
    let chunk = chunk_at(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
        false,
    )?;
    crate::chunks::warn_checksum(reader.backing_bytes(), &chunk, &[], label, warnings)?;
    reader.advance_past(&chunk)?;
    let parsed = (|| {
        let mut child =
            BoundedReader::new(reader.backing_bytes(), chunk.body().start, chunk.body().end)?;
        let version_offset = child.position();
        let major = child.i32()?;
        let minor = child.i32()?;
        if major != 1 || minor < 0 {
            return Err(GeometryError::unsupported(
                version_offset,
                "unsupported version",
            ));
        }
        read(&mut child, minor)
    })();
    warnings.optional(
        parsed,
        None,
        format_args!("{label} at offset {} dropped", chunk.header_start),
    )
}

fn read_ngons(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    vertices: usize,
    faces: usize,
    warnings: &mut Diagnostics,
) -> Result<Option<usize>, GeometryError> {
    read_sidecar_chunk(reader, archive, "mesh ngon", warnings, |child, _| {
        let count = checked_u32(child, 1 << 20)?;

        for _ in 0..count {
            let boundary = checked_u32(child, vertices)?;
            if boundary == 0 {
                continue;
            }
            let face_count = checked_u32(child, faces)?;

            for _ in 0..boundary {
                checked_index(child, vertices)?;
            }
            for _ in 0..face_count {
                checked_index(child, faces)?;
            }
        }
        Ok(count)
    })
}

fn read_mapping_tag(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Option<()>, GeometryError> {
    read_sidecar_chunk(
        reader,
        archive,
        "mesh mapping tag",
        warnings,
        |child, minor| {
            uuid(child)?;
            child.i32()?;
            crate::wire::read_finite_array::<16, cadmpeg_ir::scalar::FiniteReal>(
                child,
                "mapping transform",
            )?;
            if minor >= 1 {
                child.u32()?;
            }
            Ok(())
        },
    )
}

type DoubleVertexChunk<'a> = (usize, Option<Cow<'a, [u8]>>);

fn read_double_chunk<'a>(
    expand: MeshExpand<'a>,
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
    vertex_count: usize,
    document_budget: &mut MeshBudget,
) -> Result<DoubleVertexChunk<'a>, GeometryError> {
    let chunk = chunk_at(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
        false,
    )?;
    let mut nested_buffer = None;
    let parsed = (|| {
        let mut child =
            BoundedReader::new(reader.backing_bytes(), chunk.body().start, chunk.body().end)?;
        let version_offset = child.position();
        let major = child.i32()?;
        let minor = child.i32()?;
        if major != 1 || minor < 0 {
            return Err(GeometryError::unsupported(
                version_offset,
                "unsupported double-vertex version",
            ));
        }
        let count = checked_u32(&mut child, MAX_MESH_COUNT)?;
        let expected = count
            .checked_mul(24)
            .ok_or_else(|| error(child.position(), "double-vertex size overflow"))?;
        let buffer_start = child.position();
        nested_buffer = buffer_start
            .checked_add(8)
            .filter(|&offset| reader.backing_bytes().get(offset).copied() == Some(1))
            .and_then(|offset| offset.checked_add(1))
            .map(|offset| {
                chunk_at(
                    reader.backing_bytes(),
                    offset,
                    chunk.body().end,
                    archive,
                    false,
                )
                .map(|child| child.range())
            })
            .transpose()?;
        let bytes = read_buffer(
            expand,
            &mut child,
            MeshBufferSpec {
                expected,
                name: "double vertices",
            },
            warnings,
            document_budget,
            archive,
        )?;
        Ok((count, bytes))
    })();
    crate::chunks::warn_checksum(
        reader.backing_bytes(),
        &chunk,
        nested_buffer.as_slice(),
        &format!("mesh double vertices at offset {}", chunk.header_start),
        warnings,
    )?;
    reader.advance_past(&chunk)?;
    Ok(warnings
        .optional(
            parsed,
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!(
                "redundant mesh double vertices at offset {} dropped",
                chunk.header_start
            ),
        )?
        .unwrap_or((vertex_count, None)))
}

fn read_v5_double_vertices(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    float_vertices: &[[FiniteBinary32; 3]],
) -> Result<Option<Vec<FinitePoint3>>, GeometryError> {
    let (chunk, mut reader, (major, minor)) = crate::chunks::open_versioned_anonymous(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
        "V5 mesh double-precision userdata is not anonymous",
    )?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::undecoded(
            chunk.body().start,
            "unsupported V5 mesh double-precision userdata version",
        ));
    }
    let _float_count = reader.i32()?;
    let _double_count = reader.i32()?;
    let _float_crc = reader.u32()?;
    let _double_crc = reader.u32()?;
    let array_count = checked_u32(&mut reader, MAX_MESH_COUNT)?;
    let coordinate_bytes = array_count
        .checked_mul(24)
        .ok_or_else(|| error(reader.position(), "V5 double-vertex byte count overflow"))?;
    if coordinate_bytes > reader.remaining() {
        return Err(FramingError::Truncated {
            offset: reader.position(),
            needed: coordinate_bytes,
        }
        .into());
    }
    let mut values = Vec::new();
    for _ in 0..array_count {
        values.push([reader.f64()?, reader.f64()?, reader.f64()?]);
    }
    reader.skip_remaining()?;
    if values.len() != float_vertices.len() {
        return Ok(None);
    }
    let mut finite = Vec::new();
    for point in &values {
        let Some(point) = FinitePoint3::new(Point3::new(point[0], point[1], point[2])) else {
            return Ok(None);
        };
        finite.push(point);
    }
    Ok(v5_synchronization_ok(&values, float_vertices).then_some(finite))
}

fn read_v4v5_ngon_userdata(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    vertex_count: usize,
    face_count: usize,
) -> Result<Option<usize>, GeometryError> {
    let (chunk, mut reader, (major, minor)) = crate::chunks::open_versioned_anonymous(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
        "V4/V5 mesh n-gon userdata is not anonymous",
    )?;
    if matches!(
        verify_checksum(data, &chunk)?,
        ChecksumStatus::Mismatch { .. }
    ) {
        return Ok(None);
    }
    if major != 1 || minor < 0 {
        return Err(GeometryError::unsupported(
            chunk.body().start,
            "unsupported V4/V5 mesh n-gon userdata version",
        ));
    }
    let count_offset = reader.position();
    let raw_count = reader.i32()?;
    if raw_count <= 0 {
        reader.skip_remaining()?;
        return Ok(Some(0));
    }
    let count = usize::try_from(raw_count)
        .ok()
        .filter(|count| *count <= MAX_MESH_NGONS)
        .ok_or_else(|| GeometryError::undecoded(count_offset, "mesh n-gon count exceeds cap"))?;

    let mesh_face_count = i32::try_from(face_count)
        .map_err(|_| error(reader.position(), "mesh face count exceeds i32"))?;
    let mesh_vertex_count = i32::try_from(vertex_count)
        .map_err(|_| error(reader.position(), "mesh vertex count exceeds i32"))?;
    let mut record_count = 0_usize;
    let mut valid_indices = true;
    for _ in 0..count {
        let raw_corner_count = reader.i32()?;
        if raw_corner_count <= 0 {
            continue;
        }
        if raw_corner_count < 3 {
            return Ok(None);
        }
        let Some(corner_count) = usize::try_from(raw_corner_count)
            .ok()
            .filter(|count| *count <= MAX_MESH_NGON_CORNERS)
        else {
            return Ok(None);
        };

        for _ in 0..corner_count {
            let vertex = reader.i32()?;
            valid_indices &= vertex >= 0 && vertex < mesh_vertex_count;
        }
        let mut unused_faces = false;
        for _ in 0..corner_count {
            let face = reader.i32()?;
            if face == -1 {
                unused_faces = true;
            } else if unused_faces || face < 0 || face >= mesh_face_count {
                valid_indices = false;
            }
        }
        record_count = record_count
            .checked_add(1)
            .ok_or_else(|| error(reader.position(), "mesh n-gon count overflow"))?;
    }
    let stored_face_count = if minor >= 1 { reader.i32()? } else { 0 };
    let stored_vertex_count = if minor >= 1 { reader.i32()? } else { 0 };
    reader.skip_remaining()?;

    let valid = if stored_face_count == 0 && stored_vertex_count == 0 {
        valid_indices
    } else {
        stored_face_count == mesh_face_count && stored_vertex_count == mesh_vertex_count
    };
    if !valid {
        return Ok(None);
    }
    Ok(Some(record_count))
}

fn consume_optional_chunk(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    _warnings: &mut Diagnostics,
    label: &str,
) -> Result<(), GeometryError> {
    let _range = crate::chunks::skip_next_chunk(reader, archive, None, label)?;
    Ok(())
}

fn parse_point_channel<T, const STRIDE: usize>(
    bytes: &[u8],
    label: &str,
    mut read_coord: impl FnMut(&mut View<'_>) -> Result<T, GeometryError>,
) -> Result<Vec<[T; 3]>, GeometryError> {
    if !bytes.len().is_multiple_of(STRIDE) {
        return Err(GeometryError::unpositioned(format!(
            "invalid {label} point channel length"
        )));
    }
    let mut view = View::over_retained(bytes);
    let count = bytes.len().checked_div(STRIDE).ok_or_else(|| {
        GeometryError::unpositioned(format!("invalid {label} point channel stride"))
    })?;
    let mut points = Vec::new();
    for _ in 0..count {
        points.push([
            read_coord(&mut view)?,
            read_coord(&mut view)?,
            read_coord(&mut view)?,
        ]);
    }
    Ok(points)
}

fn parse_f32_points(bytes: &[u8]) -> Result<Vec<[FiniteBinary32; 3]>, GeometryError> {
    parse_point_channel::<FiniteBinary32, 12>(bytes, "f32", |view| {
        let value = view
            .f32_le()
            .ok_or_else(|| GeometryError::unpositioned("invalid f32 point channel length"))?;
        FiniteBinary32::new(value).ok_or_else(|| {
            GeometryError::unpositioned("f32 point channel contains nonfinite values")
        })
    })
}

fn parse_f32_vectors(bytes: &[u8]) -> Result<Vec<FiniteVector3>, GeometryError> {
    let points = parse_f32_points(bytes)?;
    let mut vectors = Vec::new();
    vectors.extend(
        points
            .into_iter()
            .map(|p| FiniteVector3::from_components(p[0].into(), p[1].into(), p[2].into())),
    );
    Ok(vectors)
}

fn parse_f64_points(bytes: &[u8]) -> Result<Vec<[f64; 3]>, GeometryError> {
    parse_point_channel::<f64, 24>(bytes, "f64", |view| {
        view.f64_le()
            .ok_or_else(|| GeometryError::unpositioned("invalid f64 point channel length"))
    })
}

fn synchronization_ok(double: &[[f64; 3]], float: &[[FiniteBinary32; 3]]) -> bool {
    double.iter().zip(float).all(|(a, b)| {
        let scale = f64::from(
            b.iter()
                .map(|value| value.get().abs())
                .fold(0.0_f32, f32::max),
        );
        a.iter().zip(b).all(|(left, right)| {
            (*left - f64::from(right.get())).abs() <= scale * EPS_MESH_SYNCHRONIZATION_OK_E6
        })
    })
}

fn v5_synchronization_ok(double: &[[f64; 3]], float: &[[FiniteBinary32; 3]]) -> bool {
    double.iter().zip(float).all(|(double, float)| {
        double.iter().zip(float).all(|(double, float)| {
            cadmpeg_core::convert::f32_from_f64(*double) == Some(float.get())
        })
    })
}

fn retained_channel(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    ctx.retain_bytes(u64_from_index(bytes.len()), "Rhino mesh raw channel")?;
    Ok(bytes.to_vec())
}

pub(crate) fn channel(
    kind: &str,
    item_size: u32,
    data: Vec<u8>,
) -> Result<TessellationChannel, GeometryError> {
    let kind = kind.to_owned().try_into().map_err(|error: &str| {
        GeometryError::unpositioned(format!("invalid mesh channel: {error}"))
    })?;
    TessellationChannel::new(
        cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
        item_size,
        kind,
        None,
        data,
    )
    .map_err(|error| GeometryError::unpositioned(format!("invalid mesh channel: {error}")))
}

fn interval(reader: &mut BoundedReader<'_>) -> Result<(), FramingError> {
    let offset = reader.position();
    let [lo, hi] = crate::wire::read_finite_array::<2, cadmpeg_ir::scalar::FiniteReal>(
        reader,
        "mesh interval",
    )?;
    if lo.get() > hi.get() {
        return Err(FramingError::Structural {
            offset,
            message: "invalid mesh interval".to_string(),
        });
    }
    Ok(())
}

/// Reads a mesh element count bounded by the codec-local `cap`.
///
/// Omits the `checked_count_bytes` remaining-bytes floor: `vertex_count` may
/// address zlib-compressed data downstream, and `face_count` is floored at
/// consumption by `reader.take(bytes)` in `read_faces`.
fn count(reader: &mut BoundedReader<'_>, cap: usize) -> Result<usize, GeometryError> {
    let offset = reader.position();
    let value = reader.i32()?;
    if value < 0
        || usize::try_from(value)
            .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?
            > cap
    {
        return Err(error(offset, "mesh count exceeds cap"));
    }
    usize::try_from(value)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))
}

fn checked_index(reader: &mut BoundedReader<'_>, count: usize) -> Result<usize, GeometryError> {
    let offset = reader.position();
    let value = usize::try_from(reader.u32()?)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?;
    if value >= count {
        return Err(GeometryError::undecoded(offset, "mesh index out of range"));
    }
    Ok(value)
}

fn checked_u32(reader: &mut BoundedReader<'_>, cap: usize) -> Result<usize, GeometryError> {
    let offset = reader.position();
    let value = usize::try_from(reader.u32()?)
        .map_err(|_| GeometryError::unpositioned("mesh count or index exceeds address space"))?;
    if value > cap {
        return Err(GeometryError::undecoded(offset, "mesh count exceeds cap"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    mod resource_limits;
    #[test]
    fn document_mesh_budget_rejects_overflow() {
        let budget = super::MeshBudget {
            used: usize::MAX,
            limit: usize::MAX,
        };
        assert_eq!(budget.admit(1), None);
    }

    #[test]
    fn a_concave_quad_is_cut_inside_its_outline() {
        use cadmpeg_ir::math::Point3;
        let vertices = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 10.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(1.0, 20.0, 0.0),
        ];
        let (triangles, _) =
            super::triangulate_faces(&[[0, 1, 2, 3]], &vertices, |point| point).expect("faces");
        let area: f64 = triangles
            .iter()
            .map(|corners| {
                let [a, b, c] = corners.map(|at| vertices[usize::try_from(at).expect("index")]);
                b.vector_from(a).cross(c.vector_from(a)).norm() / 2.0
            })
            .sum();
        assert!((area - 10.0).abs() < 1e-9, "area={area}");
    }

    #[test]
    fn numerical_audit_quad_uses_shorter_large_diagonal() {
        let vertices = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0e200, 0.0, 0.0),
            Point3::new(2.0e200, 2.0e200, 0.0),
            Point3::new(0.0, 1.0e200, 0.0),
        ];
        assert_eq!(
            super::triangulate_faces(&[[0, 1, 2, 3]], &vertices, |point| point)
                .expect("one quad triangulates"),
            (vec![[0, 1, 3], [1, 2, 3]], 0)
        );
    }

    use crate::decode::with_expand_bytes;
    use std::io::Write;

    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::scalar::FiniteBinary32;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

    use super::{
        decode, parse_mesh_correspondence_userdata, quad_face_count, read_buffer, read_faces,
        read_mapping_tag, read_ngons, synchronization_ok, triangulate_faces, MeshBudget,
        MeshBufferSpec, MeshDecodeOptions, MeshExpand, MAX_BUFFER_OUTPUT, OPENNURBS4,
        V4V5_MESH_NGON_USERDATA, V5_MESH_DOUBLE_VERTICES,
    };
    use crate::chunks::{chunk_at, ArchiveVersion, BoundedReader, FramingError};
    use crate::class_wrapper::UserdataDescriptor;
    use crate::geometry_error::GeometryError;
    use crate::loss::Diagnostics;
    use crate::settings::MillimeterScale;
    use crate::test_support::class_userdata;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::ops::Range;

    fn record_options<'a>(id: &str, userdata: &'a [UserdataDescriptor]) -> MeshDecodeOptions<'a> {
        MeshDecodeOptions {
            writer_version: None,
            association: None,
            id: crate::mesh::MeshId::Ready(
                cadmpeg_ir::ids::TessellationId::mint(id).expect("valid identity"),
            ),
            scale: MillimeterScale::IDENTITY,
            userdata,
        }
    }

    pub(super) fn decode_record(
        bytes: &[u8],
        mesh_end: usize,
        archive: ArchiveVersion,
        id: &str,
        userdata: &[UserdataDescriptor],
    ) -> Result<super::DecodedMesh, GeometryError> {
        with_expand_bytes(bytes, |expand| {
            decode(
                expand,
                bytes,
                0..mesh_end,
                archive,
                record_options(id, userdata),
                &mut MeshBudget::new(),
            )
        })
    }

    pub(super) fn read_v8<'a>(
        expand: MeshExpand<'a>,
        reader: &mut BoundedReader<'_>,
        expected: usize,
        name: &str,
        warnings: &mut Diagnostics,
        budget: &mut MeshBudget,
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>, GeometryError> {
        read_buffer(
            expand,
            reader,
            MeshBufferSpec { expected, name },
            warnings,
            budget,
            ArchiveVersion::V8,
        )
    }

    fn with_expand_policy<R>(
        data: &[u8],
        policy: DecodePolicy,
        f: impl FnOnce(MeshExpand<'_>) -> R,
    ) -> R {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(data, &arena, &policy).expect("root view");
        f(MeshExpand::new(&ctx, root))
    }

    fn raw_channels_with_one_vertex([normal, uv, curvature, color]: [bool; 4]) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend(1_i32.to_le_bytes());
        raw.extend([0_u8; 12]);
        for (present, bytes) in [(normal, 12), (uv, 8), (curvature, 16), (color, 4)] {
            raw.extend(i32::from(present).to_le_bytes());
            if present {
                raw.extend(std::iter::repeat_n(0_u8, bytes));
            }
        }
        raw
    }

    #[test]
    fn raw_mesh_channels_refuse_retained_bytes_one_below_the_channel() {
        for (uv, curvature, color, byte_count) in [
            (true, false, false, 8),
            (false, true, false, 16),
            (false, false, true, 4),
        ] {
            let raw = raw_channels_with_one_vertex([false, uv, curvature, color]);
            let read = |cap: u64| {
                let mut policy = DecodePolicy::service();
                policy.limits.max_retained_bytes = cap;
                with_expand_policy(&raw, policy, |expand| {
                    let mut reader = BoundedReader::new(&raw, 0, raw.len()).expect("reader");
                    let mut channels = Vec::new();
                    super::read_raw_channels(
                        expand.ctx(),
                        &mut reader,
                        1,
                        &mut Vec::new(),
                        &mut None,
                        &mut channels,
                        &mut Diagnostics::new(),
                    )
                    .map(|()| channels.len())
                })
            };
            let refused = read(byte_count - 1).expect_err("one byte below the channel");
            assert!(matches!(
                refused,
                GeometryError::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                    if limit.operation == "Rhino mesh raw channel"
            ));
            assert_eq!(read(byte_count).expect("exact channel bytes"), 1);
        }
    }

    fn chunk(body: &[u8]) -> Vec<u8> {
        crate::test_support::test_dump::crc_chunk(ArchiveVersion::V5, crate::wire::ANONYMOUS, body)
    }

    fn buffer(value: &[u8], method: u8) -> Vec<u8> {
        let mut result = (u32::try_from(value.len()).expect("fixture value fits u32"))
            .to_le_bytes()
            .to_vec();
        result.extend(crc32fast::hash(value).to_le_bytes());
        result.push(method);
        if method == 0 {
            result.extend(value);
        } else {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(value).expect("zlib write");
            result.extend(chunk(&encoder.finish().expect("zlib finish")));
        }
        result
    }

    fn v5_double_userdata_payload(points: &[[f64; 3]]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(1_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(3_i32.to_le_bytes());
        body.extend(3_i32.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        body.extend((i32::try_from(points.len()).expect("fixture value fits i32")).to_le_bytes());
        for point in points {
            for coordinate in point {
                body.extend(coordinate.to_le_bytes());
            }
        }
        chunk(&body)
    }

    fn v5_double_userdata_descriptor(range: Range<usize>) -> UserdataDescriptor {
        UserdataDescriptor::Known(class_userdata(
            range,
            V5_MESH_DOUBLE_VERTICES,
            V5_MESH_DOUBLE_VERTICES,
            None,
        ))
    }

    fn v4v5_ngon_userdata_payload(
        minor: i32,
        vertices: &[i32],
        faces: &[i32],
        mesh_face_count: i32,
        mesh_vertex_count: i32,
        suffix: &[u8],
    ) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(1_i32.to_le_bytes());
        body.extend(minor.to_le_bytes());
        body.extend(1_i32.to_le_bytes());
        body.extend((i32::try_from(vertices.len()).expect("fixture value fits i32")).to_le_bytes());
        body.extend(vertices.iter().flat_map(|value| value.to_le_bytes()));
        body.extend(faces.iter().flat_map(|value| value.to_le_bytes()));
        if minor >= 1 {
            body.extend(mesh_face_count.to_le_bytes());
            body.extend(mesh_vertex_count.to_le_bytes());
        }
        body.extend(suffix);
        chunk(&body)
    }

    fn v4v5_ngon_userdata_descriptor(range: Range<usize>) -> UserdataDescriptor {
        UserdataDescriptor::Known(class_userdata(
            range,
            V4V5_MESH_NGON_USERDATA,
            V4V5_MESH_NGON_USERDATA,
            Some(OPENNURBS4),
        ))
    }

    fn correspondence_userdata_payload(version: i32, mapping: bool) -> Vec<u8> {
        let mut body = version.to_le_bytes().to_vec();
        body.extend(7_i32.to_le_bytes());
        for value in 0..30 {
            body.extend((f64::from(value)).to_le_bytes());
        }
        if mapping {
            body.extend(2_i32.to_le_bytes());
            body.extend(17_i32.to_le_bytes());
            body.extend((-1_i32).to_le_bytes());
        } else {
            body.extend(23_i32.to_le_bytes());
        }
        body.extend([0xde, 0xad]);
        body
    }

    #[test]
    fn mesh_correspondence_userdata_reads_v1_and_rejects_later_major() {
        for mapping in [true, false] {
            let body = correspondence_userdata_payload(1, mapping);
            parse_mesh_correspondence_userdata(&body, 0..body.len(), mapping)
                .expect("version-one correspondence payload");
            let future = correspondence_userdata_payload(2, mapping);
            assert!(matches!(
                parse_mesh_correspondence_userdata(&future, 0..future.len(), mapping),
                Err(GeometryError::UnsupportedVersion { .. })
            ));
        }
    }

    fn compressed_mesh() -> Vec<u8> {
        mesh_with_vertex_buffer_method(0)
    }

    pub(super) fn mesh_with_vertex_buffer_method(method: u8) -> Vec<u8> {
        let mut payload = vec![0x30];
        payload.extend(3_i32.to_le_bytes());
        payload.extend(1_i32.to_le_bytes());
        for _ in 0..4 {
            payload.extend(0.0_f64.to_le_bytes());
            payload.extend(1.0_f64.to_le_bytes());
        }
        payload.extend([0; 16]);
        payload.extend([0; 64]);
        payload.extend(0_i32.to_le_bytes());
        payload.extend([0; 5]);
        payload.extend(1_i32.to_le_bytes());
        payload.extend([0, 1, 2, 2]);
        let mut vertices = Vec::new();
        for value in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            vertices.extend(value.to_le_bytes());
        }
        payload.extend(buffer(&vertices, method));
        for _ in 0..4 {
            payload.extend(0_u32.to_le_bytes());
        }
        payload
    }

    #[test]
    fn compressed_mesh_retains_admitted_positions_and_normals() {
        let mut bytes = compressed_mesh();
        bytes.truncate(bytes.len() - 16);
        let mut normals = Vec::new();
        for value in [0.0_f32, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0] {
            normals.extend(value.to_le_bytes());
        }
        bytes.extend(buffer(&normals, 0));
        for _ in 0..3 {
            bytes.extend(0_u32.to_le_bytes());
        }
        let decoded = decode_record(
            &bytes,
            bytes.len(),
            ArchiveVersion::V5,
            "synthetic:test:tessellation#admitted-lanes",
            &[],
        )
        .expect("finite mesh lanes");
        assert_eq!(
            decoded.tessellation.vertices()[1].get(),
            Point3::new(1.0, 0.0, 0.0)
        );
        let normals = decoded.tessellation.vertex_normals();
        assert_eq!(normals.len(), 3);
        assert_eq!(normals[2].get(), Vector3::new(0.0, 0.0, 1.0));
        assert!(decoded.warnings.is_empty(), "{:?}", decoded.warnings);
    }

    #[test]
    fn later_mesh_fields_require_the_post_2006_writer_gate() {
        let mut bytes = compressed_mesh();
        bytes[0] = 0x35;
        bytes.extend([0_u8; 16]);
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0_i32.to_le_bytes());
        bytes.push(0);
        let decoded = decode_record(
            &bytes,
            bytes.len(),
            ArchiveVersion::V5,
            "synthetic:test:tessellation#legacy-minor-five",
            &[],
        );
        let decoded = decoded.expect("unstamped post-2006 fields are recoverable");
        assert!(decoded.losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::SourceWriterStampUnverified.kind()
        }));
    }

    #[test]
    fn v5_double_userdata_restores_exact_vertices_without_crc_admission() {
        let delta = 2_f64.powi(-25);
        let points = [[0.0, 0.0, 0.0], [1.0 + delta, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = compressed_mesh();
        let payload_start = bytes.len();
        bytes.extend(v5_double_userdata_payload(&points));
        let descriptor = v5_double_userdata_descriptor(payload_start..bytes.len());
        let decoded = decode_record(
            &bytes,
            payload_start,
            ArchiveVersion::V5,
            "synthetic:test:tessellation#v5-double",
            std::slice::from_ref(&descriptor),
        )
        .expect("V5 double userdata mesh");
        assert_eq!(decoded.tessellation.vertices()[1].x, 1.0 + delta);
        assert!(decoded.warnings.is_empty(), "{:?}", decoded.warnings);
    }

    #[test]
    fn v5_double_userdata_count_mismatch_retains_float_vertices() {
        let delta = 2_f64.powi(-25);
        let points = [[0.0, 0.0, 0.0], [1.0 + delta, 0.0, 0.0]];
        let mut bytes = compressed_mesh();
        let payload_start = bytes.len();
        bytes.extend(v5_double_userdata_payload(&points));
        let descriptor = v5_double_userdata_descriptor(payload_start..bytes.len());
        let decoded = decode_record(
            &bytes,
            payload_start,
            ArchiveVersion::V5,
            "synthetic:test:tessellation#v5-double-mismatch",
            std::slice::from_ref(&descriptor),
        )
        .expect("float mesh survives V5 double userdata mismatch");
        assert_eq!(decoded.tessellation.vertices()[1].x, 1.0);
        assert!(decoded
            .warnings
            .iter()
            .any(|warning| warning.starts_with("redundant V5 mesh double-precision userdata")));
    }

    #[test]
    fn v4v5_ngon_userdata_cases() {
        type Case<'a> = (
            &'a str,
            &'a str,
            i32,
            [i32; 3],
            i32,
            i32,
            &'a [u8],
            bool,
            usize,
        );
        #[rustfmt::skip]
        let cases: [Case<'_>; 4] = [
            ("v4v5_ngon_userdata_reports_admitted_group_count", "v4v5-ngon", 1, [0, 1, 2], 1, 3, &[0xa5, 0x5a], false, 1),
            ("v4v5_ngon_userdata_rejects_bad_validation_counts", "v4v5-ngon-invalid", 1, [0, 1, 2], 99, 3, &[], false, 0),
            ("v4v5_ngon_userdata_old_counts_reject_bad_indices", "v4v5-ngon-bad-index", 0, [0, 1, 99], 0, 0, &[], false, 0),
            ("v4v5_ngon_userdata_crc_rejects_records", "v4v5-ngon-crc", 1, [0, 1, 2], 1, 3, &[], true, 0),
        ];
        for (name, id, version, verts, v_count, f_count, tail, corrupt_crc, expected) in cases {
            let mut bytes = compressed_mesh();
            let payload_start = bytes.len();
            bytes.extend(v4v5_ngon_userdata_payload(
                version,
                &verts,
                &[0, -1, -1],
                v_count,
                f_count,
                tail,
            ));
            if corrupt_crc {
                let crc = bytes.len() - 1;
                bytes[crc] ^= 1;
            }
            let descriptor = v4v5_ngon_userdata_descriptor(payload_start..bytes.len());
            let source = format!("synthetic:test:tessellation#{id}");
            let decoded = decode_record(
                &bytes,
                payload_start,
                ArchiveVersion::V5,
                &source,
                std::slice::from_ref(&descriptor),
            )
            .unwrap_or_else(|error| panic!("{name}: decode legacy n-gon userdata: {error:?}"));
            assert_eq!(decoded.ngon_count, expected, "{name}");
            if expected > 0 {
                assert!(
                    decoded.warnings.is_empty(),
                    "{name}: {:?}",
                    decoded.warnings
                );
            } else {
                assert!(
                    decoded
                        .warnings
                        .iter()
                        .any(|warning| warning.starts_with("V4/V5 mesh n-gon userdata")),
                    "{name}: {:?}",
                    decoded.warnings
                );
            }
        }
    }

    #[test]
    fn zlib_buffer_consumes_one_stream_only() {
        let mut bytes = buffer(&[4, 5, 6, 7], 1);
        bytes.extend(buffer(&[8], 0));
        with_expand_bytes(&bytes, |expand| {
            let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
            let mut warnings = Diagnostics::new();
            let mut document_budget = MeshBudget::new();
            assert_eq!(
                read_v8(
                    expand,
                    &mut reader,
                    4,
                    "test",
                    &mut warnings,
                    &mut document_budget
                )
                .expect("buffer")
                .as_deref(),
                Some(&[4, 5, 6, 7][..])
            );
            assert_eq!(
                read_v8(
                    expand,
                    &mut reader,
                    1,
                    "test",
                    &mut warnings,
                    &mut document_budget
                )
                .expect("next")
                .as_deref(),
                Some(&[8][..])
            );
        });
    }

    #[test]
    fn bytes_after_a_zlib_member_are_refused_at_their_offset() {
        let valid = buffer(&[1, 2, 3, 4], 1);
        let mut body = valid[21..valid.len() - 4].to_vec();
        let member_end = 21 + body.len();
        body.push(0);
        let mut bytes = valid[..9].to_vec();
        bytes.extend(chunk(&body));
        let mut document_budget = MeshBudget::new();
        with_expand_bytes(&bytes, |expand| {
            let refused = read_v8(
                expand,
                &mut BoundedReader::new(&bytes, 0, bytes.len()).expect("reader"),
                4,
                "trailing",
                &mut Diagnostics::new(),
                &mut document_budget,
            );
            assert!(
                matches!(
                    refused,
                    Err(GeometryError::Malformed(FramingError::Structural { offset, .. }))
                        if offset == member_end
                ),
                "{refused:?}"
            );
        });
        assert_eq!(document_budget.used, 0);
    }

    #[test]
    fn dropped_compressed_buffer_keeps_its_document_budget_charge() {
        let bytes = buffer(&[1, 2, 3, 4], 1);
        let mut document_budget = MeshBudget::with_limit(4);
        with_expand_bytes(&bytes, |expand| {
            let mut warnings = Diagnostics::new();
            let mut first = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
            assert_eq!(
                read_v8(
                    expand,
                    &mut first,
                    3,
                    "first",
                    &mut warnings,
                    &mut document_budget
                )
                .expect("first buffer inflates then drops"),
                None
            );
            assert_eq!(document_budget.used, 4);
            assert_eq!(warnings.len(), 1);
            let mut second = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
            let refused = read_v8(
                expand,
                &mut second,
                4,
                "second",
                &mut warnings,
                &mut document_budget,
            );
            assert!(
                matches!(
                    refused,
                    Err(GeometryError::Malformed(FramingError::Structural { ref message, .. }))
                        if message.contains("document mesh buffer budget exceeded")
                ),
                "a dropped-but-retained buffer must still occupy the document cap: {refused:?}"
            );
        });
    }

    #[test]
    fn bad_method_and_truncated_zlib_fail() {
        let mut bad = vec![1, 0, 0, 0];
        bad.extend(0_u32.to_le_bytes());
        bad.push(9);
        with_expand_bytes(&bad, |expand| {
            let mut reader = BoundedReader::new(&bad, 0, bad.len()).expect("reader");
            let error = read_v8(
                expand,
                &mut reader,
                1,
                "bad",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            )
            .expect_err("unknown compressed-buffer method");
            assert!(
                matches!(
                    error,
                    GeometryError::Malformed(FramingError::Structural { ref message, .. })
                        if message.contains("compressed-buffer method")
                ),
                "{error:?}"
            );
        });
        let mut truncated = buffer(&[1, 2, 3], 1);
        truncated.truncate(truncated.len() - 2);
        with_expand_bytes(&truncated, |expand| {
            let mut reader = BoundedReader::new(&truncated, 0, truncated.len()).expect("reader");
            let error = read_v8(
                expand,
                &mut reader,
                3,
                "short",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            )
            .expect_err("truncated compressed buffer chunk");
            assert!(
                matches!(
                    error,
                    GeometryError::Malformed(FramingError::OutOfBounds { .. })
                ),
                "{error:?}"
            );
        });
    }

    #[test]
    fn output_cap_rejects_before_allocation() {
        let mut bytes = (u32::try_from(MAX_BUFFER_OUTPUT).expect("cap") + 1)
            .to_le_bytes()
            .to_vec();
        bytes.extend([0; 5]);
        with_expand_bytes(&bytes, |expand| {
            let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
            let error = read_v8(
                expand,
                &mut reader,
                1,
                "bomb",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            )
            .expect_err("declared buffer output exceeds cap");
            assert!(
                matches!(
                    error,
                    GeometryError::Malformed(FramingError::Structural { ref message, .. })
                        if message.contains("invalid bomb size")
                ),
                "{error:?}"
            );
        });
    }

    #[test]
    fn document_budget_rejects_second_complete_mesh() {
        let bytes = compressed_mesh();
        let mut budget = MeshBudget::with_limit(36);
        with_expand_bytes(&bytes, |expand| {
            decode(
                expand,
                &bytes,
                0..bytes.len(),
                ArchiveVersion::V5,
                record_options("synthetic:test:tessellation#first", &[]),
                &mut budget,
            )
            .expect("first mesh");
            let error = decode(
                expand,
                &bytes,
                0..bytes.len(),
                ArchiveVersion::V5,
                record_options("synthetic:test:tessellation#second", &[]),
                &mut budget,
            )
            .expect_err("second mesh exceeds aggregate budget");
            assert!(matches!(error, GeometryError::Malformed(_)));
            assert!(error
                .to_string()
                .contains("document mesh buffer budget exceeded (MAX_DOCUMENT_BUFFER_OUTPUT)"));
            assert_eq!(expand.ctx().resource_refusal(), None);
        });
    }

    #[test]
    fn face_widths_and_quad_split_are_deterministic() {
        for (vertices, width) in [(255_usize, 1_i32), (256, 2), (65_535, 2), (65_536, 4)] {
            let mut bytes = width.to_le_bytes().to_vec();
            for index in [0_u32, 1, 2, 2] {
                match width {
                    1 => bytes.push(u8::try_from(index).expect("fixture value fits u8")),
                    2 => bytes.extend(
                        (u16::try_from(index).expect("fixture value fits u16")).to_le_bytes(),
                    ),
                    4 => bytes.extend(index.to_le_bytes()),
                    _ => panic!("unexpected branch"),
                }
            }
            {
                let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
                assert_eq!(
                    read_faces(&mut reader, vertices, 1).expect("face"),
                    vec![[0, 1, 2, 2]]
                );
            };
        }
    }

    #[test]
    fn synchronization_uses_relative_max_coordinate_tolerance() {
        assert!(synchronization_ok(
            &[[0.0, 0.0, 0.0]],
            &[([0.0, 0.0, 0.0].map(|value| FiniteBinary32::new(value).expect("finite")))]
        ));
        assert!(synchronization_ok(
            &[[1_000_000.0, 0.0, 0.0]],
            &[([1_000_000.5, 0.0, 0.0].map(|value| FiniteBinary32::new(value).expect("finite")))]
        ));
        assert!(!synchronization_ok(
            &[[1_000_000.0, 0.0, 0.0]],
            &[([1_002.0, 0.0, 0.0].map(|value| FiniteBinary32::new(value).expect("finite")))]
        ));
    }

    #[test]
    fn mapping_and_ngon_chunks_validate_nested_versions() {
        let mut mapping = 1_i32.to_le_bytes().to_vec();
        mapping.extend(1_i32.to_le_bytes());
        mapping.extend([0; 16]);
        mapping.extend(7_i32.to_le_bytes());
        mapping.extend((0..16).flat_map(|_| 1.0_f64.to_le_bytes()));
        mapping.extend(3_u32.to_le_bytes());
        let mapping = chunk(&mapping);
        let mut bytes = vec![0; 3];
        bytes.extend(mapping);
        let end = bytes.len();
        let mut reader = BoundedReader::new(&bytes, 3, end).expect("reader");
        read_mapping_tag(&mut reader, ArchiveVersion::V5, &mut Diagnostics::new())
            .expect("mapping");

        let mut ngon = 1_i32.to_le_bytes().to_vec();
        ngon.extend(0_i32.to_le_bytes());
        ngon.extend(1_u32.to_le_bytes());
        ngon.extend(3_u32.to_le_bytes());
        ngon.extend([0_u32, 1, 2].into_iter().flat_map(u32::to_le_bytes));
        ngon.extend(1_u32.to_le_bytes());
        let ngon = chunk(&ngon);
        let mut bytes = vec![0; 5];
        bytes.extend(ngon);
        let end = bytes.len();
        let mut reader = BoundedReader::new(&bytes, 5, end).expect("reader");
        read_ngons(
            &mut reader,
            ArchiveVersion::V5,
            3,
            1,
            &mut Diagnostics::new(),
        )
        .expect("ngon");
    }

    #[test]
    fn a_damaged_side_record_leaves_the_mesh() {
        let words = |values: &[u32]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let mapping = |last: f64| {
            let mut body = words(&[1, 0, 0, 0, 0, 0, 0]);
            body.extend(
                [1.0; 15]
                    .into_iter()
                    .chain([last])
                    .flat_map(f64::to_le_bytes),
            );
            chunk(&body)
        };
        let ngon = |face: u32| chunk(&words(&[1, 0, 1, 3, 1, 0, 1, 2, face]));
        let doubles = |major: u32, value: f64| {
            let points = [0.0, 0.0, 0.0, value, 0.0, 0.0, 0.0, 1.0, 0.0];
            let mut body = words(&[major, 0, 3]);
            body.extend(buffer(&points.map(f64::to_le_bytes).concat(), 0));
            chunk(&body)
        };
        let exact = 1.0 + 2_f64.powi(-25);
        for (case, records, x, warned) in [
            (
                "whole",
                [mapping(1.0), ngon(0), doubles(1, exact)],
                exact,
                0,
            ),
            (
                "mapping",
                [mapping(f64::NAN), ngon(0), doubles(1, exact)],
                exact,
                1,
            ),
            (
                "polygon",
                [mapping(1.0), ngon(9999), doubles(1, exact)],
                exact,
                1,
            ),
            (
                "doubles",
                [mapping(1.0), ngon(0), doubles(2, exact)],
                1.0,
                1,
            ),
        ] {
            let [mapping, ngon, doubles] = records;
            let mut bytes = compressed_mesh();
            bytes[0] = 0x37;
            bytes.extend([0; 4 + 16 + 4]);
            bytes.extend(mapping);
            bytes.extend([0, 0, 0, 1]);
            bytes.extend(ngon);
            bytes.push(1);
            bytes.extend(doubles);
            let decoded = with_expand_bytes(&bytes, |expand| {
                let mut options = record_options("synthetic:test:tessellation#side", &[]);
                options.writer_version = Some(200_912_010);
                decode(
                    expand,
                    &bytes,
                    0..bytes.len(),
                    ArchiveVersion::V8,
                    options,
                    &mut MeshBudget::new(),
                )
            })
            .unwrap_or_else(|error| panic!("{case}: {error:?}"));
            assert_eq!(decoded.tessellation.vertices()[1].x, x, "{case}");
            assert_eq!(decoded.tessellation.triangles().len(), 1, "{case}");
            assert_eq!(
                decoded.warnings.len(),
                warned,
                "{case}: {:?}",
                decoded.warnings
            );
        }
    }

    #[test]
    fn a_wrong_buffer_checksum_keeps_the_vertices() {
        let mut bytes = compressed_mesh();
        let vertices = 1.0_f32.to_le_bytes();
        let first = bytes.len() - 16 - 36;
        assert_eq!(bytes[first + 12..first + 16], vertices);
        bytes[first - 2] ^= 1;
        let decoded = decode_record(
            &bytes,
            bytes.len(),
            ArchiveVersion::V5,
            "synthetic:test:tessellation#checksum",
            &[],
        )
        .expect("the vertices have their stated length");
        assert_eq!(decoded.tessellation.vertices()[1].x, 1.0);
        let codes = decoded.warnings.iter().map(|loss| loss.code);
        assert!(codes.eq([Some(crate::loss::RhinoLossCode::IntegrityFailure)]));
    }

    #[test]
    fn nested_mapping_crc_mismatch_warns_and_consumes_boundary() {
        let mut mapping = 1_i32.to_le_bytes().to_vec();
        mapping.extend(1_i32.to_le_bytes());
        mapping.extend([0; 16]);
        mapping.extend(7_i32.to_le_bytes());
        mapping.extend((0..16).flat_map(|_| 1.0_f64.to_le_bytes()));
        mapping.extend(3_u32.to_le_bytes());
        let mut bytes = chunk(&mapping);
        let crc = bytes.len() - 1;
        bytes[crc] ^= 1;
        let end = bytes.len();
        let mut reader = BoundedReader::new(&bytes, 0, end).expect("reader");
        let mut warnings = Diagnostics::new();
        read_mapping_tag(&mut reader, ArchiveVersion::V5, &mut warnings).expect("mapping");
        assert_eq!(reader.position(), end);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("mapping tag CRC mismatch"));
    }

    #[test]
    fn future_v5_mesh_minor_is_retained_unsupported() {
        let bytes = [0x38_u8];
        let result = decode_record(
            &bytes,
            bytes.len(),
            ArchiveVersion::V5,
            "synthetic:test:tessellation#future-v5-minor",
            &[],
        );
        assert!(matches!(
            result,
            Err(GeometryError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn nested_compressed_buffer_inflates_from_a_child_window() {
        let inner = buffer(&[9, 8, 7, 6], 1);
        let bytes = chunk(&inner);
        with_expand_bytes(&bytes, |expand| {
            let outer =
                chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V8, false).expect("outer chunk");
            let mut child = BoundedReader::new(&bytes, outer.body().start, outer.body().end)
                .expect("child reader");
            let decoded = read_v8(
                expand,
                &mut child,
                4,
                "nested",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            )
            .expect("nested buffer");
            assert_eq!(decoded.as_deref(), Some(&[9, 8, 7, 6][..]));
        });
    }

    #[test]
    fn cumulative_compressed_expansion_trips_the_platform_decompression_ceiling() {
        let first = buffer(&[1, 2, 3], 1);
        let second = buffer(&[4, 5, 6], 1);
        let mut data = first.clone();
        data.extend_from_slice(&second);
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_decompressed_bytes_total = 4;
        with_expand_policy(&data, policy, |expand| {
            let mut reader = BoundedReader::new(&data, 0, data.len()).expect("reader");
            let decoded = read_v8(
                expand,
                &mut reader,
                3,
                "first",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            )
            .expect("first expansion");
            assert_eq!(decoded.as_deref(), Some(&[1, 2, 3][..]));
            let refused = read_v8(
                expand,
                &mut reader,
                3,
                "second",
                &mut Diagnostics::new(),
                &mut MeshBudget::new(),
            );
            assert!(
                matches!(
                    refused,
                    Err(GeometryError::Codec(cadmpeg_core::CodecError::ResourceLimit(limit)))
                        if limit.dimension == cadmpeg_core::decode::ResourceDimension::DecompressedBytes
                ),
                "cumulative expansion must be refused: {refused:?}"
            );
        });
    }

    #[test]
    fn quad_uses_shorter_diagonal_and_collapses_duplicate_vertex() {
        let vertices = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ];
        assert_eq!(
            triangulate_faces(&[[0, 1, 2, 3], [0, 1, 2, 2]], &vertices, |point| point)
                .expect("quad and triangle triangulate"),
            (vec![[0, 1, 3], [1, 2, 3], [0, 1, 2]], 0)
        );
        assert_eq!(quad_face_count(&[[0, 1, 2, 3], [0, 1, 2, 2]]), 1);
    }

    #[test]
    fn only_a_mesh_with_a_split_quad_has_derived_triangles() {
        let quad = crate::test_support::test_archive::mesh_payload(1, 0, false, false);
        let mut triangle = quad.clone();
        let face = triangle
            .windows(4)
            .position(|window| window == [0, 2, 3, 1])
            .expect("second face");
        triangle[face..face + 4].copy_from_slice(&[0, 2, 3, 3]);
        let computed = |bytes: &[u8]| {
            decode_record(
                bytes,
                bytes.len(),
                ArchiveVersion::V5,
                "synthetic:test:tessellation#faces",
                &[],
            )
            .expect("the mesh decodes")
            .computed_field()
        };
        assert_eq!(
            computed(&quad),
            Some(cadmpeg_ir::field_name!("mesh.triangles"))
        );
        assert_eq!(computed(&triangle), None);
    }

    #[test]
    fn ngon_rejects_index_equal_to_count() {
        let mut ngon = 1_i32.to_le_bytes().to_vec();
        ngon.extend(0_i32.to_le_bytes());
        ngon.extend(1_u32.to_le_bytes());
        ngon.extend(3_u32.to_le_bytes());
        ngon.extend([0_u32, 1, 3].into_iter().flat_map(u32::to_le_bytes));
        ngon.extend(0_u32.to_le_bytes());
        let bytes = chunk(&ngon);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        assert_eq!(
            read_ngons(&mut reader, ArchiveVersion::V8, 3, 1, &mut warnings).expect("bounded"),
            None
        );
        assert!(!warnings.is_empty());
    }

    #[test]
    fn degenerate_mesh_face_is_reported_when_dropped() {
        let mut bytes = crate::test_support::test_archive::mesh_payload(1, 0, false, false);
        let face_offset = bytes
            .windows(4)
            .position(|window| window == [0, 2, 3, 1])
            .expect("second face");
        bytes[face_offset..face_offset + 4].copy_from_slice(&[0, 0, 1, 1]);
        let decoded = decode_record(
            &bytes,
            bytes.len(),
            ArchiveVersion::V5,
            "synthetic:test:tessellation#degenerate-face",
            &[],
        )
        .expect("mesh decodes");
        assert_eq!(decoded.tessellation.mesh().triangles().len(), 1);
        assert!(
            decoded
                .warnings
                .iter()
                .any(|w| w.message.contains("degenerate")),
            "{:?}",
            decoded.warnings
        );
    }

    #[test]
    fn unsynced_body_double_vertices_report_redundant_field_repaired() {
        let mut bytes = crate::test_support::test_archive::mesh_payload(3, 7, false, true);
        let dbl_chunk = |points: &[[f64; 3]]| {
            let raw = points
                .iter()
                .flatten()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>();
            let mut body = 1_i32.to_le_bytes().to_vec();
            body.extend(0_i32.to_le_bytes());
            body.extend(4_u32.to_le_bytes());
            body.extend(crate::test_support::test_archive::stored_buffer(&raw));
            chunk(&body)
        };
        let original = dbl_chunk(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        assert!(bytes.ends_with(&original), "trailing double-vertex chunk");
        bytes.truncate(bytes.len() - original.len());
        bytes.extend(dbl_chunk(&[
            [100.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]));
        let decoded = with_expand_bytes(&bytes, |expand| {
            let mut options = record_options("synthetic:test:tessellation#unsynced-doubles", &[]);
            options.writer_version = Some(200_606_010);
            decode(
                expand,
                &bytes,
                0..bytes.len(),
                ArchiveVersion::V6,
                options,
                &mut MeshBudget::new(),
            )
        })
        .expect("mesh decodes with float vertices");
        assert!(
            decoded
                .warnings
                .iter()
                .any(|w| w.code == Some(crate::loss::RhinoLossCode::RedundantFieldRepaired)),
            "{:?}",
            decoded.warnings
        );
    }

    #[test]
    fn v5_double_vertices_rejects_negative_minor_version() {
        let mut body = Vec::new();
        body.extend(1_i32.to_le_bytes());
        body.extend((-1_i32).to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_i32.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        body.extend(0_u32.to_le_bytes());
        let bytes = chunk(&body);
        let descriptor = class_userdata(
            0..bytes.len(),
            V5_MESH_DOUBLE_VERTICES,
            V5_MESH_DOUBLE_VERTICES,
            None,
        );
        let err = super::read_v5_double_vertices(&bytes, &descriptor, ArchiveVersion::V5, &[])
            .expect_err("negative minor version must be rejected");
        assert!(
            matches!(
                err,
                crate::geometry_error::GeometryError::Malformed(
                    crate::chunks::FramingError::Unsupported { .. }
                )
            ),
            "{err:?}"
        );
    }

    #[test]
    fn sidecar_chunk_shorter_than_version_pair_is_dropped_with_warning() {
        let bytes = chunk(&[1_u8, 2, 3, 4]);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let parsed = super::read_mapping_tag(&mut reader, ArchiveVersion::V5, &mut warnings)
            .expect("short sidecar chunk must be dropped, not fail");
        assert!(parsed.is_none());
        assert!(!warnings.is_empty(), "expected warning for short sidecar");
    }

    #[test]
    fn double_vertex_chunk_shorter_than_version_pair_falls_back_with_warning() {
        let bytes = chunk(&[1_u8, 2, 3, 4]);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let mut budget = MeshBudget::new();
        with_expand_policy(&bytes, DecodePolicy::service(), |expand| {
            let (count, values) = super::read_double_chunk(
                expand,
                &mut reader,
                ArchiveVersion::V5,
                &mut warnings,
                0,
                &mut budget,
            )
            .expect("short double-vertex chunk must fall back, not fail");
            assert_eq!(count, 0);
            assert!(values.is_none());
        });
        assert!(
            !warnings.is_empty(),
            "expected warning for short double-vertex chunk"
        );
    }
}
