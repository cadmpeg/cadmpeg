// SPDX-License-Identifier: Apache-2.0
//! Rhino `ON_SubD` control-cage decoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::ops::Range;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::subd::SubdScheme;
use cadmpeg_ir::subd::{
    SubdCage, SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdFaceSide, SubdPlaneFrame,
    SubdSurface, SubdSymmetry, SubdSymmetryKind, SubdVertex, SubdVertexTag,
};
use cadmpeg_ir::transform::Transform;

use crate::chunks::{
    finish_anonymous_direct_chunk, open_versioned_anonymous, warn_checksum, warn_unread_bytes,
    ArchiveVersion, BoundedReader, FramingError,
};
use crate::class_wrapper::ClassUserdata;
use crate::settings::MillimeterScale;

/// The cage under `placement`. A symmetry whose plane is not a symmetry plane
/// under it is absent from the result.
pub(crate) fn placed(
    cage: &SubdCage,
    placement: Transform,
) -> Result<SubdCage, cadmpeg_ir::subd::SubdError> {
    let vertices = cage
        .vertices()
        .iter()
        .map(|vertex| {
            let point = placement.apply_point(vertex.point().get()).ok_or_else(|| {
                cadmpeg_ir::subd::SubdError::EditRefused(
                    "a cage vertex leaves the finite range under its placement".into(),
                )
            })?;
            let mut vertex = vertex.clone();
            vertex.set_point(point);
            Ok(vertex)
        })
        .collect::<Result<_, _>>()?;
    let faces = if placement.orientation().is_some_and(|sign| sign < 0.0) {
        cage.faces()
            .iter()
            .map(turned_over)
            .collect::<Result<_, _>>()?
    } else {
        cage.faces().to_vec()
    };
    SubdCage::new(
        vertices,
        cage.edges().to_vec(),
        faces,
        cage.symmetries()
            .iter()
            .filter_map(|symmetry| placed_symmetry(symmetry, placement))
            .collect(),
    )
}

/// A similarity keeps a reflection a reflection. No other placement does.
fn placed_symmetry(symmetry: &SubdSymmetry, placement: Transform) -> Option<SubdSymmetry> {
    placement.similarity(EPS_SYMMETRY_PLACEMENT)?;
    let axis = |axis: cadmpeg_ir::scalar::UnitVector3| {
        placement.apply_vector(*axis.as_raw())?.get().unit()
    };
    let mut placed = symmetry.clone();
    placed.plane = SubdPlaneFrame::new(
        placement.apply_point(symmetry.plane.origin().get())?.get(),
        axis(symmetry.plane.first_axis())?,
        axis(symmetry.plane.second_axis())?,
    )
    .ok()?;
    Some(placed)
}

/// The plane `normal · p + offset = 0` as a frame whose axes cross to the
/// unit normal, or nothing where the normal has no direction.
fn plane_frame(equation: [f64; 4], scale: MillimeterScale) -> Option<SubdPlaneFrame> {
    let [x, y, z, offset] = equation;
    let (unit, length) =
        cadmpeg_ir::scalar::UnitVector3::normalized_with_length(Vector3::new(x, y, z))?;
    let distance = crate::settings::scaled_coordinate(-offset / length.get(), scale)
        .ok()?
        .get();
    let [first, second] = unit.derived_basis().map(Vector3::from);
    let unit = Vector3::from(unit);
    SubdPlaneFrame::new(
        Point3::new(unit.x * distance, unit.y * distance, unit.z * distance),
        first,
        second,
    )
    .ok()
}

fn turned_over(face: &SubdFace) -> Result<SubdFace, cadmpeg_ir::subd::SubdError> {
    let turned = |side: &SubdFaceSide| SubdFaceSide {
        edges: side
            .edges
            .iter()
            .rev()
            .map(|used| SubdEdgeUse {
                edge: used.edge,
                reversed: !used.reversed,
            })
            .collect(),
        ..SubdFaceSide::new()
    };
    SubdFace::new(face.sides().iter().rev().map(turned).collect())
}

pub(crate) const ON_SUBD: crate::wire::Uuid = crate::wire::Uuid::from_canonical([
    0xf0, 0x9b, 0xa4, 0xd9, 0x45, 0x5b, 0x42, 0xc3, 0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85, 0x3b,
]);

pub(crate) const SUBD_MESH_PROXY_USERDATA: crate::wire::Uuid = crate::wire::Uuid::from_canonical([
    0x28, 0x68, 0xb9, 0xcd, 0x28, 0xae, 0x4e, 0xa7, 0x80, 0x73, 0xbd, 0x39, 0x0b, 0x3e, 0x97, 0xc8,
]);

const ANONYMOUS: u32 = 0x4000_8000;
/// Largest departure from a similarity that keeps a symmetry plane.
const EPS_SYMMETRY_PLACEMENT: f64 = 1.0e-9;
const EMPTY_CONTENT_SHA1: [u8; 20] = [
    0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90,
    0xaf, 0xd8, 0x07, 0x09,
];
// resource-cap: MAX_LEVELS = 2
const MAX_LEVELS: usize = 64;
// resource-cap: MAX_COMPONENTS_PER_LEVEL = 2
const MAX_COMPONENTS_PER_LEVEL: usize = 4_000_000;

#[derive(Debug, Clone)]
pub(crate) struct DecodedSubd {
    pub(crate) surface: SubdSurface,
    /// Stored content that the cage does not state.
    pub(crate) unmapped: BTreeSet<UnmappedSubdContent>,
    pub(crate) enum_diagnostics: Vec<SubdEnumDiagnostic>,
    pub(crate) warnings: Diagnostics,
}

/// Authored content of a `SubDimple` that a neutral cage has no field for. The
/// caches of the record (saved limit points, render meshes, bounds, serial
/// numbers, and hashes) follow from the cage and are not content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnmappedSubdContent {
    Symmetry,
    RefinedLevels,
    TextureMapping,
    TexturePoints,
    FacePacking,
    FaceMaterialChannels,
    FaceColors,
    ComponentGroups,
    EdgeSharpness,
}

impl fmt::Display for UnmappedSubdContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Symmetry => "a symmetry other than a reflection in a plane",
            Self::RefinedLevels => "subdivision levels above the control cage",
            Self::TextureMapping => "a texture-coordinate type or mapping",
            Self::TexturePoints => "custom texture points",
            Self::FacePacking => "face packing",
            Self::FaceMaterialChannels => "face material channels",
            Self::FaceColors => "face colors",
            Self::ComponentGroups => "component group IDs",
            Self::EdgeSharpness => {
                "an edge sharpness, which the class reads only from archive version 80 on"
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeshProxyFingerprint {
    pub(crate) face_count: usize,
    pub(crate) vertex_count: usize,
    pub(crate) face_sha1: [u8; 20],
    pub(crate) vertex_sha1: [u8; 20],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubdEnumDiagnostic {
    SymmetryType(u8),
    SymmetryCoordinateSystem(u8),
}

impl std::fmt::Display for SubdEnumDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SymmetryType(value) => {
                write!(f, "SubD symmetry type {value} mapped to neutral Unset")
            }
            Self::SymmetryCoordinateSystem(value) => {
                write!(
                    f,
                    "SubD symmetry coordinate system {value} mapped to neutral Unset"
                )
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum SubdError {
    UnsupportedVersion { offset: usize, message: String },
    Malformed { offset: usize, message: String },
    Undecoded { message: String },
    Unpositioned { message: String },
    Resource(cadmpeg_core::decode::ResourceLimit),
}

impl fmt::Display for SubdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { offset, message } => {
                write!(formatter, "{message} at byte {offset}")
            }
            Self::Malformed { offset, message } => write!(formatter, "{message} at byte {offset}"),
            Self::Undecoded { message } => formatter.write_str(message),
            Self::Unpositioned { message } => formatter.write_str(message),
            Self::Resource(limit) => cadmpeg_core::CodecError::ResourceLimit(*limit).fmt(formatter),
        }
    }
}

impl std::error::Error for SubdError {}

impl crate::loss::PartError for SubdError {
    fn is_limit(&self) -> bool {
        matches!(self, Self::Resource(_))
    }
}

impl crate::wire::DecoderBound for SubdError {
    fn decoder_bound(self) -> Self {
        match self {
            Self::Malformed { offset, message } => Self::Undecoded {
                message: format!("{message} at byte {offset}"),
            },
            other => other,
        }
    }
}

fn insert_incidence(incidence: &mut HashMap<u32, HashSet<u32>>, key: u32, value: u32) -> bool {
    let values = incidence.entry(key).or_default();
    if values.contains(&value) {
        return false;
    }

    values.insert(value)
}

impl From<cadmpeg_core::CodecError> for SubdError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        match error {
            cadmpeg_core::CodecError::ResourceLimit(limit) => Self::Resource(limit),
            other => Self::Unpositioned {
                message: other.to_string(),
            },
        }
    }
}

impl From<FramingError> for SubdError {
    fn from(value: FramingError) -> Self {
        let message = value.to_string();
        match value {
            FramingError::Resource(limit) => Self::Resource(limit),
            FramingError::Unsupported { .. } | FramingError::Unbound { .. } => {
                Self::Undecoded { message }
            }
            FramingError::Truncated { offset, .. }
            | FramingError::InvalidLength { offset, .. }
            | FramingError::Structural { offset, .. }
            | FramingError::Overflow { offset }
            | FramingError::OutOfBounds { offset, .. } => Self::Malformed { offset, message },
            FramingError::InvalidHeader
            | FramingError::Unpositioned { .. }
            | FramingError::MissingEof => Self::Unpositioned { message },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComponentType {
    Vertex,
    Edge,
    Face,
}

#[derive(Debug, Clone, Copy)]
struct ComponentPointer {
    archive_id: u32,
    direction: bool,
}

#[derive(Debug, Clone)]
struct ComponentBase {
    source_offset: usize,
    archive_id: u32,
}

#[derive(Debug, Clone)]
struct RawVertex {
    base: ComponentBase,
    point: FinitePoint3,
    tag: Option<SubdVertexTag>,
    edges: Vec<ComponentPointer>,
    faces: Vec<ComponentPointer>,
}

#[derive(Debug, Clone)]
struct RawEdge {
    base: ComponentBase,
    tag: Option<SubdEdgeTag>,
    sector_coefficients: Option<[FiniteReal; 2]>,
    sharpness: [NonNegativeReal; 2],
    vertices: [ComponentPointer; 2],
    faces: Vec<ComponentPointer>,
}

#[derive(Debug, Clone)]
struct RawFace {
    base: ComponentBase,
    edges: Vec<ComponentPointer>,
}

#[derive(Debug, Clone)]
struct RawLevel {
    source_offset: usize,
    vertices: Vec<RawVertex>,
    edges: Vec<RawEdge>,
    faces: Vec<RawFace>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Addition {
    Absent,
    Present,
    End,
}

pub(crate) fn supported_class(class_uuid: crate::wire::Uuid) -> bool {
    class_uuid == ON_SUBD
}

/// The first encoded writer version of openNURBS 7.17. Earlier versions store
/// a wrong sector coefficient on a smooth edge that ends at a corner.
const CORNER_COEFFICIENT_VERSION: i64 = 0x8000_0000 | ((7 * 128 + 17) << 18);

fn drop_corner_coefficients(level: &mut RawLevel, warnings: &mut Diagnostics) {
    let corners = level
        .vertices
        .iter()
        .filter(|vertex| vertex.tag == Some(SubdVertexTag::Corner))
        .map(|vertex| vertex.base.archive_id)
        .collect::<HashSet<_>>();
    let mut dropped = 0_usize;
    for edge in &mut level.edges {
        let wrong = edge.tag != Some(SubdEdgeTag::Crease)
            && edge.sector_coefficients.is_some_and(|values| {
                edge.vertices.iter().zip(values).any(|(vertex, value)| {
                    corners.contains(&vertex.archive_id) && (0.0..=1.0).contains(&value.get())
                })
            });
        if wrong {
            edge.sector_coefficients = None;
            if let Some(next) = dropped.checked_add(1) {
                dropped = next;
            }
        }
    }
    if dropped > 0 {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!(
                "redundant sector coefficients of {dropped} smooth SubD edges that end at a corner were dropped, because writers before openNURBS 7.17 store wrong ones"
            ),
        );
    }
}

pub(crate) struct SubdDecodeOptions {
    pub(crate) writer_version: Option<i64>,
    pub(crate) scale: MillimeterScale,
    pub(crate) id: cadmpeg_ir::ids::SubdId,
}

pub(crate) fn decode(
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    options: SubdDecodeOptions,
) -> Result<Option<DecodedSubd>, SubdError> {
    let SubdDecodeOptions {
        writer_version,
        scale,
        id,
    } = options;
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let mut warnings = Diagnostics::new();
    let has_subdimple = reader.u8()?;
    match has_subdimple {
        0 => {
            finish_payload(&mut reader)?;
            Ok(None)
        }
        1 => {
            let (chunk, mut child, (major, minor)) = open_versioned_anonymous(
                data,
                reader.position(),
                reader.end(),
                archive,
                "SubDimple is not anonymous",
            )
            .map_err(framing_as_subd)?;
            if major != 1 || minor < 0 {
                return Err(SubdError::UnsupportedVersion {
                    offset: chunk.body().start,
                    message: format!("unsupported SubDimple version {major}.{minor}"),
                });
            }
            let mut enum_diagnostics = Vec::new();
            let SubDimple {
                mut level,
                symmetry,
                mut unmapped,
                children,
            } = read_subdimple(
                &mut child,
                archive,
                minor,
                &mut enum_diagnostics,
                &mut warnings,
            )?;
            let mirror = match symmetry {
                StoredSymmetry::Reflection(equation) => plane_frame(equation, scale),
                StoredSymmetry::Absent | StoredSymmetry::Other => None,
            };
            if mirror.is_none() && !matches!(symmetry, StoredSymmetry::Absent) {
                unmapped.insert(UnmappedSubdContent::Symmetry);
            }
            if writer_version.is_some_and(|version| version < CORNER_COEFFICIENT_VERSION) {
                drop_corner_coefficients(&mut level, &mut warnings);
            }
            let surface = materialize(level, mirror, scale, id)?;
            finish_anonymous_direct_chunk(
                &mut reader,
                &chunk,
                &child,
                &children,
                "SubD",
                &mut warnings,
            )?;
            finish_payload(&mut reader)?;
            Ok(Some(DecodedSubd {
                surface,
                unmapped,
                enum_diagnostics,
                warnings,
            }))
        }
        value => Err(malformed(
            range.start,
            format!("invalid has_subdimple value {value}"),
        )),
    }
}

pub(crate) fn decode_mesh_proxy(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    options: SubdDecodeOptions,
    fingerprint: MeshProxyFingerprint,
    warnings: &mut Diagnostics,
) -> Result<Option<DecodedSubd>, SubdError> {
    let (outer, mut reader, (major, version)) = open_versioned_anonymous(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
        "SubD mesh proxy payload is not anonymous",
    )
    .map_err(framing_as_subd)?;
    if major != 1 || version <= 0 {
        return Err(SubdError::UnsupportedVersion {
            offset: outer.body().start,
            message: format!("unsupported SubD mesh proxy version {major}.{version}"),
        });
    }
    let valid = reader.bool()?;
    if !valid {
        return Ok(None);
    }

    let embedded_start = reader.position();
    let embedded_end = embedded_subd_end(&reader, archive)?;
    let decoded = decode(data, embedded_start..embedded_end, archive, options)?;
    let consumed = embedded_end
        .checked_sub(reader.position())
        .ok_or_else(|| malformed(reader.position(), "embedded SubD overran proxy reader"))?;
    reader.skip(consumed)?;
    let face_count = reader.i32()?;
    let vertex_count = reader.i32()?;
    let (face_sha1, face_sha1_range) = read_proxy_sha1(&mut reader, archive, warnings)?;
    let (vertex_sha1, vertex_sha1_range) = read_proxy_sha1(&mut reader, archive, warnings)?;
    reader.skip_remaining()?;
    let mut excluded = Vec::with_capacity(3);
    if embedded_end
        .checked_sub(embedded_start)
        .is_some_and(|len| len > 1)
    {
        let start = embedded_start
            .checked_add(1)
            .ok_or_else(|| malformed(embedded_start, "embedded SubD range overflow"))?;
        excluded.push(start..embedded_end);
    }
    excluded.push(face_sha1_range);
    excluded.push(vertex_sha1_range);
    warn_checksum(data, &outer, &excluded, "SubD mesh proxy", warnings)?;

    let transform_is_identity = identity_userdata_transform(data, &extra.transform_range)?;
    let counts_match = usize::try_from(face_count).ok() == Some(fingerprint.face_count)
        && usize::try_from(vertex_count).ok() == Some(fingerprint.vertex_count);
    let hashes_match = face_sha1 == fingerprint.face_sha1 && vertex_sha1 == fingerprint.vertex_sha1;
    let parent_mesh_is_valid = fingerprint.face_count > 0 && fingerprint.vertex_count > 2;
    let hashes_are_set = face_sha1 != EMPTY_CONTENT_SHA1 && vertex_sha1 != EMPTY_CONTENT_SHA1;
    if !transform_is_identity
        || !parent_mesh_is_valid
        || !hashes_are_set
        || !counts_match
        || !hashes_match
    {
        return Ok(None);
    }
    Ok(decoded)
}

fn embedded_subd_end(
    reader: &BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<usize, SubdError> {
    let mut probe = *reader;
    match probe.u8()? {
        0 => Ok(probe.position()),
        1 => Ok(anonymous_chunk(&probe, archive, "SubD proxy payload")?.next_offset()),
        value => Err(malformed(
            reader.position(),
            format!("invalid SubD proxy has_subdimple value {value}"),
        )),
    }
}

#[derive(Clone, Copy)]
enum ChunkFinish {
    Direct,
    ChecksumOnly,
}

fn read_versioned_chunk<T>(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    chunk_label: &str,
    version_label: &str,
    finish: ChunkFinish,
    warnings: &mut Diagnostics,
    parse: impl FnOnce(&mut BoundedReader<'_>, i32) -> Result<T, SubdError>,
) -> Result<(T, Range<usize>), SubdError> {
    let (chunk, mut reader, minor) =
        versioned_chunk(parent, archive, chunk_label, version_label, 0)?;
    if matches!(finish, ChunkFinish::ChecksumOnly) {
        warn_checksum(parent.backing_bytes(), &chunk, &[], chunk_label, warnings)?;
    }
    let value = parse(&mut reader, minor)?;
    match finish {
        ChunkFinish::Direct => {
            finish_anonymous_direct_chunk(parent, &chunk, &reader, &[], "SubD", warnings)?;
        }
        ChunkFinish::ChecksumOnly => parent.advance_past(&chunk)?,
    }
    Ok((value, chunk.range()))
}

fn read_proxy_sha1(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<([u8; 20], Range<usize>), SubdError> {
    read_versioned_chunk(
        parent,
        archive,
        "SubD mesh proxy SHA-1",
        "SubD mesh proxy SHA-1",
        ChunkFinish::ChecksumOnly,
        warnings,
        |reader, _| Ok(reader.array()?),
    )
}

fn identity_userdata_transform(data: &[u8], range: &Range<usize>) -> Result<bool, SubdError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let mut identity = true;
    for index in 0..16 {
        let value = reader.f64()?;
        let expected = if matches!(index, 0 | 5 | 10 | 15) {
            1.0
        } else {
            0.0
        };
        identity &= value == expected;
    }
    reader.skip_remaining()?;
    Ok(identity)
}

struct SubDimple {
    level: RawLevel,
    symmetry: StoredSymmetry,
    unmapped: BTreeSet<UnmappedSubdContent>,
    children: Vec<Range<usize>>,
}

fn read_subdimple(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    minor: i32,
    enum_diagnostics: &mut Vec<SubdEnumDiagnostic>,
    warnings: &mut Diagnostics,
) -> Result<SubDimple, SubdError> {
    let level_count = capped_u32(reader, MAX_LEVELS, "SubD level count")?;
    reader.u32()?;
    reader.u32()?;
    reader.u32()?;
    read_finite_values(reader, 6, "SubD global bounding box")?;

    let mut level_zero = None;
    let mut symmetry = StoredSymmetry::Absent;
    let mut unmapped = BTreeSet::new();
    if level_count > 1 {
        unmapped.insert(UnmappedSubdContent::RefinedLevels);
    }
    let mut children = Vec::new();
    for expected_level in 0..level_count {
        let start = reader.position();
        let level = read_level(reader, archive, expected_level, &mut unmapped, warnings)?;

        children.push(start..reader.position());
        validate_level(&level, expected_level)?;
        if expected_level == 0 {
            level_zero = Some(level);
        }
    }

    if minor >= 1 {
        let texture_type = reader.u8()?;
        let start = reader.position();
        let mapping = read_mapping_tag(reader, archive, warnings)?;
        if texture_type != 0 || mapping.is_none_or(|id| id != [0; 16]) {
            unmapped.insert(UnmappedSubdContent::TextureMapping);
        }

        children.push(start..reader.position());
    }
    if minor >= 2 {
        let start = reader.position();
        symmetry = read_symmetry(reader, archive, enum_diagnostics, warnings)?;

        children.push(start..reader.position());
    }
    if minor >= 3 {
        reader.u64()?;
    }
    if minor >= 4 {
        reader.bool()?;
        if reader.take(16)? != [0; 16] {
            unmapped.insert(UnmappedSubdContent::FacePacking);
        }
        reader.bool()?;
        let start = reader.position();
        read_subd_hash(reader, archive, warnings)?;

        children.push(start..reader.position());
    }

    let level = level_zero.ok_or_else(|| malformed(reader.position(), "SubD has no level zero"))?;
    Ok(SubDimple {
        level,
        symmetry,
        unmapped,
        children,
    })
}

fn read_level(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_level: usize,
    unmapped: &mut BTreeSet<UnmappedSubdContent>,
    warnings: &mut Diagnostics,
) -> Result<RawLevel, SubdError> {
    let (chunk, mut reader, (major, minor)) = open_versioned_anonymous(
        parent.backing_bytes(),
        parent.position(),
        parent.end(),
        archive,
        "SubD level is not anonymous",
    )
    .map_err(framing_as_subd)?;
    if major != 1 || minor < 0 {
        return Err(SubdError::UnsupportedVersion {
            offset: chunk.body().start,
            message: format!("unsupported SubD level version {major}.{minor}"),
        });
    }
    let level_index_offset = reader.position();
    let level_index = usize::from(reader.u16()?);
    if level_index != expected_level {
        return Err(malformed(
            level_index_offset,
            format!("SubD level index {level_index} does not equal {expected_level}"),
        ));
    }
    for algorithm in 0..3 {
        let algorithm_offset = reader.position();
        if reader.u8()? != 4 {
            return Err(malformed(
                algorithm_offset,
                format!("SubD algorithm byte {algorithm} is not Catmull-Clark"),
            ));
        }
    }
    read_finite_values(&mut reader, 6, "SubD control bounding box")?;
    let partitions_offset = reader.position();
    let partitions = [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?];
    validate_partitions(partitions, partitions_offset)?;
    let vertex_count = partition_count(partitions[0], partitions[1], partitions_offset)?;
    let edge_count = partition_count(partitions[1], partitions[2], partitions_offset)?;
    let face_count = partition_count(partitions[2], partitions[3], partitions_offset)?;
    let component_count = vertex_count
        .checked_add(edge_count)
        .and_then(|value| value.checked_add(face_count))
        .ok_or_else(|| malformed(reader.position(), "SubD component count overflow"))?;
    if component_count > MAX_COMPONENTS_PER_LEVEL {
        return Err(malformed(
            reader.position(),
            "SubD level component count exceeds cap",
        ));
    }
    if component_count
        .checked_mul(10)
        .is_none_or(|needed| needed > reader.remaining())
    {
        return Err(malformed(
            reader.position(),
            "SubD component count exceeds bounded minimum record size",
        ));
    }

    let mut vertices = Vec::new();
    for archive_id in partitions[0]..partitions[1] {
        vertices.push(read_vertex(
            &mut reader,
            archive,
            archive_id,
            level_index,
            unmapped,
        )?);
    }
    let mut edges = Vec::new();
    for archive_id in partitions[1]..partitions[2] {
        edges.push(read_edge(
            &mut reader,
            archive,
            archive_id,
            level_index,
            unmapped,
        )?);
    }
    let mut faces = Vec::new();
    for archive_id in partitions[2]..partitions[3] {
        faces.push(read_face(
            &mut reader,
            archive,
            archive_id,
            level_index,
            unmapped,
        )?);
    }
    if minor >= 1 {
        reader.u8()?;
    }
    let level = RawLevel {
        source_offset: chunk.header_start,
        vertices,
        edges,
        faces,
    };
    finish_anonymous_direct_chunk(parent, &chunk, &reader, &[], "SubD", warnings)?;
    Ok(level)
}

fn read_vertex(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_id: u32,
    level: usize,
    unmapped: &mut BTreeSet<UnmappedSubdContent>,
) -> Result<RawVertex, SubdError> {
    let base = read_base(reader, archive, expected_id, level, unmapped)?;
    let tag_offset = reader.position();
    let tag = match reader.u8()? {
        0 => None,
        1 => Some(SubdVertexTag::Smooth),
        2 => Some(SubdVertexTag::Crease),
        3 => Some(SubdVertexTag::Corner),
        4 => Some(SubdVertexTag::Dart),
        _ => return Err(malformed(tag_offset, "invalid SubD vertex tag")),
    };
    let point = point(reader, "SubD control point")?;
    let edge_count = usize::from(reader.u16()?);
    let face_count = usize::from(reader.u16()?);
    let saved_limit_marker = reader.u8()?;
    if saved_limit_marker != 0 {
        let limit_offset = reader.position();
        let limit_count = capped_u32(reader, face_count, "saved SubD limit-point count")?;
        if limit_count == 0 {
            return Err(malformed(
                limit_offset,
                "saved SubD limit-point list is empty",
            ));
        }
        for _ in 0..limit_count {
            read_finite_values(reader, 12, "saved SubD limit point")?;
            read_pointer(reader, true)?;
        }
    }
    let edges_count_offset = reader.position();
    let serialized_edges = usize::from(reader.u16()?);
    if serialized_edges != edge_count {
        return Err(malformed(
            edges_count_offset,
            "SubD vertex serialized edge count disagrees",
        ));
    }
    let edges = read_pointers(reader, edge_count, false)?;
    let faces_count_offset = reader.position();
    let serialized_faces = usize::from(reader.u16()?);
    if serialized_faces != face_count {
        return Err(malformed(
            faces_count_offset,
            "SubD vertex serialized face count disagrees",
        ));
    }
    let faces = read_pointers(reader, face_count, false)?;
    read_record_end(reader, archive)?;
    Ok(RawVertex {
        base,
        point,
        tag,
        edges,
        faces,
    })
}

fn read_edge(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_id: u32,
    level: usize,
    unmapped: &mut BTreeSet<UnmappedSubdContent>,
) -> Result<RawEdge, SubdError> {
    let base = read_base(reader, archive, expected_id, level, unmapped)?;
    let tag_offset = reader.position();
    let tag = match reader.u8()? {
        0 => None,
        1 => Some(SubdEdgeTag::Smooth),
        2 => Some(SubdEdgeTag::Crease),
        4 => Some(SubdEdgeTag::SmoothX),
        _ => return Err(malformed(tag_offset, "invalid SubD edge tag")),
    };
    let face_count = usize::from(reader.u16()?);
    let [first, second] =
        crate::wire::read_finite_array::<2, FiniteReal>(reader, "SubD edge sector coefficient")?;
    let sector_coefficients = Some([first, second]);
    let start_offset = reader.position();
    let start = validate_sharpness(reader.f64()?, start_offset)?;
    let vertex_count_offset = reader.position();
    if reader.u16()? != 2 {
        return Err(malformed(
            vertex_count_offset,
            "SubD edge vertex count is not two",
        ));
    }
    let endpoint_list = read_pointers(reader, 2, false)?;
    let vertices = [endpoint_list[0], endpoint_list[1]];
    let faces_count_offset = reader.position();
    let serialized_faces = usize::from(reader.u16()?);
    if serialized_faces != face_count {
        return Err(malformed(
            faces_count_offset,
            "SubD edge serialized face count disagrees",
        ));
    }
    let faces = read_pointers(reader, face_count, false)?;
    if archive.value() < 80 && start != NonNegativeReal::ZERO {
        unmapped.insert(UnmappedSubdContent::EdgeSharpness);
    }
    let mut sharpness = if archive.value() < 80 {
        [NonNegativeReal::ZERO; 2]
    } else {
        [start, start]
    };
    if archive.value() < 70 {
        expect_zero(reader, "SubD edge end marker")?;
    } else {
        if archive.value() >= 80 {
            let end_addition_offset = reader.position();
            match reader.u8()? {
                8 => {
                    let end_offset = reader.position();
                    sharpness[1] = validate_sharpness(reader.f64()?, end_offset)?;
                }
                255 => {
                    return Ok(RawEdge {
                        base,
                        tag,
                        sector_coefficients,
                        sharpness,
                        vertices,
                        faces,
                    });
                }
                value => {
                    return Err(malformed(
                        end_addition_offset,
                        format!("invalid SubD end-sharpness addition size {value}"),
                    ));
                }
            }
        }
        finish_additions(reader, archive)?;
    }
    Ok(RawEdge {
        base,
        tag,
        sector_coefficients,
        sharpness,
        vertices,
        faces,
    })
}

fn read_face(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_id: u32,
    level: usize,
    unmapped: &mut BTreeSet<UnmappedSubdContent>,
) -> Result<RawFace, SubdError> {
    let base = read_base(reader, archive, expected_id, level, unmapped)?;
    reader.u32()?;
    reader.u32()?;
    let edge_count = usize::from(reader.u16()?);
    let edges_count_offset = reader.position();
    let serialized_edges = usize::from(reader.u16()?);
    if serialized_edges != edge_count {
        return Err(malformed(
            edges_count_offset,
            "SubD face serialized edge count disagrees",
        ));
    }
    let edges = read_pointers(reader, edge_count, false)?;
    if archive.value() < 70 {
        expect_zero(reader, "SubD face end marker")?;
    } else {
        match consume_known_addition(reader, archive, 34, "SubD face packing rectangle")? {
            Addition::End => return Ok(RawFace { base, edges }),
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::FacePacking);
                reader.skip(2)?;
                read_finite_values(reader, 4, "SubD face packing rectangle")?;
            }
        }
        match consume_known_addition(reader, archive, 4, "SubD face material channel")? {
            Addition::End => return Ok(RawFace { base, edges }),
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::FaceMaterialChannels);
                reader.u32()?;
            }
        }
        match consume_known_addition(reader, archive, 4, "SubD face color")? {
            Addition::End => return Ok(RawFace { base, edges }),
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::FaceColors);
                reader.u32()?;
            }
        }
        match consume_known_addition(reader, archive, 4, "SubD face pack ID")? {
            Addition::End => return Ok(RawFace { base, edges }),
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::FacePacking);
                reader.u32()?;
            }
        }
        match consume_known_addition(reader, archive, 4, "SubD face texture points")? {
            Addition::End => return Ok(RawFace { base, edges }),
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::TexturePoints);
                let expected_chunks = edge_count
                    .checked_div(10)
                    .ok_or_else(|| malformed(reader.position(), "texture chunk count overflow"))?;
                let ten_count_offset = reader.position();
                let ten_count = capped_u32(reader, expected_chunks, "SubD texture chunk count")?;
                if ten_count != expected_chunks {
                    return Err(malformed(
                        ten_count_offset,
                        "SubD texture chunk count disagrees with edge count",
                    ));
                }
                for _ in 0..ten_count {
                    let size_offset = reader.position();
                    if reader.u8()? != 240 {
                        return Err(malformed(
                            size_offset,
                            "SubD ten-point addition size is not 240",
                        ));
                    }
                    read_finite_values(reader, 30, "SubD texture points")?;
                }
                let remainder = edge_count
                    .checked_rem(10)
                    .ok_or_else(|| malformed(reader.position(), "texture remainder overflow"))?;
                if remainder > 0 {
                    let expected_bytes = remainder.checked_mul(24).ok_or_else(|| {
                        malformed(reader.position(), "texture remainder overflow")
                    })?;
                    let expected = u8::try_from(expected_bytes)
                        .map_err(|_| malformed(reader.position(), "texture remainder overflow"))?;
                    let size_offset = reader.position();
                    if reader.u8()? != expected {
                        return Err(malformed(
                            size_offset,
                            "SubD texture remainder size disagrees",
                        ));
                    }
                    let value_count = remainder.checked_mul(3).ok_or_else(|| {
                        malformed(reader.position(), "texture remainder overflow")
                    })?;
                    read_finite_values(reader, value_count, "SubD texture points")?;
                }
            }
        }
        finish_additions(reader, archive)?;
    }
    Ok(RawFace { base, edges })
}

fn read_base(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_id: u32,
    expected_level: usize,
    unmapped: &mut BTreeSet<UnmappedSubdContent>,
) -> Result<ComponentBase, SubdError> {
    let source_offset = reader.position();
    let archive_id = reader.u32()?;
    if archive_id != expected_id {
        return Err(malformed(
            source_offset,
            format!("SubD component archive ID {archive_id} does not equal {expected_id}"),
        ));
    }
    reader.u32()?;
    let level_offset = reader.position();
    let subdivision_level = reader.u16()?;
    if usize::from(subdivision_level) != expected_level {
        return Err(malformed(
            level_offset,
            "SubD component subdivision level disagrees with its level",
        ));
    }
    if archive.value() < 70 {
        let saved_offset = reader.position();
        let saved_size = reader.u8()?;
        if !matches!(saved_size, 0 | 4) {
            return Err(malformed(
                saved_offset,
                "invalid saved subdivision-point size",
            ));
        }
        if saved_size != 0 {
            read_finite_values(reader, 3, "saved subdivision point")?;
        }
        let deprecated_offset = reader.position();
        let deprecated_size = reader.u8()?;
        if !matches!(deprecated_size, 0 | 4) {
            return Err(malformed(
                deprecated_offset,
                "invalid deprecated SubD vector size",
            ));
        }
        if deprecated_size != 0 {
            read_finite_values(reader, 3, "deprecated SubD vector")?;
        }
    } else {
        match consume_known_addition(reader, archive, 24, "SubD displacement")? {
            Addition::End => {
                return Ok(ComponentBase {
                    source_offset,
                    archive_id,
                })
            }
            Addition::Absent => {}
            Addition::Present => read_finite_values(reader, 3, "deprecated SubD displacement")?,
        }
        match consume_known_addition(reader, archive, 4, "SubD group ID")? {
            Addition::End => {
                return Ok(ComponentBase {
                    source_offset,
                    archive_id,
                })
            }
            Addition::Absent => {}
            Addition::Present => {
                unmapped.insert(UnmappedSubdContent::ComponentGroups);
                reader.u32()?;
            }
        }
        match consume_known_addition(reader, archive, 5, "SubD symmetry-next")? {
            Addition::End => {
                return Ok(ComponentBase {
                    source_offset,
                    archive_id,
                })
            }
            Addition::Absent => {}
            Addition::Present => read_untyped_pointer(reader)?,
        }
        finish_additions(reader, archive)?;
    }
    Ok(ComponentBase {
        source_offset,
        archive_id,
    })
}

fn consume_known_addition(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected: u8,
    label: &str,
) -> Result<Addition, SubdError> {
    loop {
        let addition_offset = reader.position();
        match reader.u8()? {
            0 => return Ok(Addition::Absent),
            value if value == expected => return Ok(Addition::Present),
            254 => consume_anonymous(reader, archive, label)?,
            255 => return Ok(Addition::End),
            value => {
                return Err(malformed(
                    addition_offset,
                    format!("invalid {label} addition size {value}"),
                ));
            }
        }
    }
}

fn finish_additions(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<(), SubdError> {
    loop {
        match reader.u8()? {
            255 => return Ok(()),
            254 => consume_anonymous(reader, archive, "future SubD addition")?,
            0 => {}
            size => reader.skip(usize::from(size))?,
        }
    }
}

fn read_record_end(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<(), SubdError> {
    if archive.value() < 70 {
        expect_zero(reader, "SubD component end marker")
    } else {
        finish_additions(reader, archive)
    }
}

fn read_pointers(
    reader: &mut BoundedReader<'_>,
    count: usize,
    allow_null: bool,
) -> Result<Vec<ComponentPointer>, SubdError> {
    if count
        .checked_mul(5)
        .is_none_or(|needed| needed > reader.remaining())
    {
        return Err(malformed(
            reader.position(),
            "SubD pointer count exceeds remaining bytes",
        ));
    }
    let mut pointers = Vec::new();
    for _ in 0..count {
        pointers.push(read_pointer(reader, allow_null)?);
    }
    Ok(pointers)
}

fn read_pointer(
    reader: &mut BoundedReader<'_>,
    allow_null: bool,
) -> Result<ComponentPointer, SubdError> {
    let pointer_offset = reader.position();
    let archive_id = reader.u32()?;
    let flags_offset = reader.position();
    let flags = reader.u8()?;
    if flags & !0x1 != 0 {
        return Err(malformed(
            flags_offset,
            "SubD component pointer has unknown flag bits",
        ));
    }
    if archive_id == 0 && (!allow_null || flags != 0) {
        return Err(malformed(
            pointer_offset,
            "invalid null SubD component pointer",
        ));
    }
    Ok(ComponentPointer {
        archive_id,
        direction: flags & 1 != 0,
    })
}

fn read_untyped_pointer(reader: &mut BoundedReader<'_>) -> Result<(), SubdError> {
    let pointer_offset = reader.position();
    let archive_id = reader.u32()?;
    let flags = reader.u8()?;
    if flags & !0x7 != 0
        || (archive_id == 0 && flags != 0)
        || (archive_id != 0 && !matches!(flags & 0x6, 0x2 | 0x4 | 0x6))
    {
        return Err(malformed(
            pointer_offset,
            "invalid SubD symmetry-next pointer",
        ));
    }
    Ok(())
}

fn validate_level(level: &RawLevel, expected_level: usize) -> Result<(), SubdError> {
    let component_count = level
        .vertices
        .len()
        .checked_add(level.edges.len())
        .and_then(|value| value.checked_add(level.faces.len()))
        .ok_or_else(|| malformed(level.source_offset, "SubD map size overflow"))?;
    let mut types = HashMap::new();

    for vertex in &level.vertices {
        types.insert(vertex.base.archive_id, ComponentType::Vertex);
    }
    for edge in &level.edges {
        types.insert(edge.base.archive_id, ComponentType::Edge);
    }
    for face in &level.faces {
        types.insert(face.base.archive_id, ComponentType::Face);
    }
    if types.len() != component_count {
        return Err(malformed(level.source_offset, "duplicate SubD archive ID"));
    }
    for vertex in &level.vertices {
        resolve_all(&types, &vertex.edges, ComponentType::Edge)?;
        resolve_all(&types, &vertex.faces, ComponentType::Face)?;
    }
    for edge in &level.edges {
        resolve_all(&types, &edge.vertices, ComponentType::Vertex)?;
        resolve_all(&types, &edge.faces, ComponentType::Face)?;
        if edge.vertices[0].archive_id == edge.vertices[1].archive_id {
            return Err(malformed(
                edge.base.source_offset,
                "SubD edge has identical endpoints",
            ));
        }
    }
    for face in &level.faces {
        resolve_all(&types, &face.edges, ComponentType::Edge)?;
        if face.edges.len() < 3 {
            return Err(malformed(
                face.base.source_offset,
                "SubD face has fewer than three edge uses",
            ));
        }
    }

    let vertex_edges = incidence_from_edges(level);
    let vertex_faces = incidence_from_faces(level)?;
    let edge_faces = edge_face_incidence(level)?;
    for vertex in &level.vertices {
        compare_incidence(
            &vertex.edges,
            vertex_edges.get(&vertex.base.archive_id),
            "vertex-edge",
        )?;
        compare_incidence(
            &vertex.faces,
            vertex_faces.get(&vertex.base.archive_id),
            "vertex-face",
        )?;
    }
    for edge in &level.edges {
        compare_incidence(
            &edge.faces,
            edge_faces.get(&edge.base.archive_id),
            "edge-face",
        )?;
    }
    if expected_level == 0 {
        if let Some(vertex) = level.vertices.iter().find(|vertex| vertex.tag.is_none()) {
            return Err(malformed(
                vertex.base.source_offset,
                "level-zero SubD vertex has unset tag",
            ));
        }
        if let Some(edge) = level.edges.iter().find(|edge| edge.tag.is_none()) {
            return Err(malformed(
                edge.base.source_offset,
                "level-zero SubD edge has unset tag",
            ));
        }
    }
    Ok(())
}

fn incidence_from_edges(
    level: &RawLevel,
) -> std::collections::HashMap<u32, std::collections::HashSet<u32>> {
    let mut result = HashMap::new();

    for edge in &level.edges {
        for vertex in edge.vertices {
            insert_incidence(&mut result, vertex.archive_id, edge.base.archive_id);
        }
    }
    result
}

fn incidence_from_faces(level: &RawLevel) -> Result<HashMap<u32, HashSet<u32>>, SubdError> {
    let mut edges = HashMap::new();

    for edge in &level.edges {
        edges.insert(edge.base.archive_id, edge);
    }
    let mut result = HashMap::new();

    for face in &level.faces {
        let mut first = None;
        let mut previous_end = None;
        for edge_use in &face.edges {
            let edge = edges.get(&edge_use.archive_id).ok_or_else(|| {
                malformed(face.base.source_offset, "face references missing SubD edge")
            })?;
            let endpoints = [edge.vertices[0].archive_id, edge.vertices[1].archive_id];
            let (start, end) = if edge_use.direction {
                (endpoints[1], endpoints[0])
            } else {
                (endpoints[0], endpoints[1])
            };
            if previous_end.is_some_and(|value| value != start) {
                return Err(malformed(
                    face.base.source_offset,
                    "SubD face ring is not endpoint-continuous",
                ));
            }
            first.get_or_insert(start);
            previous_end = Some(end);
            insert_incidence(&mut result, start, face.base.archive_id);
            insert_incidence(&mut result, end, face.base.archive_id);
        }
        if first != previous_end {
            return Err(malformed(
                face.base.source_offset,
                "SubD face ring is not closed",
            ));
        }
    }
    Ok(result)
}

fn edge_face_incidence(level: &RawLevel) -> Result<HashMap<u32, HashSet<u32>>, SubdError> {
    let mut result = HashMap::new();

    for face in &level.faces {
        for edge in &face.edges {
            if !insert_incidence(&mut result, edge.archive_id, face.base.archive_id) {
                return Err(malformed(
                    face.base.source_offset,
                    "SubD face repeats an edge",
                ));
            }
        }
    }
    Ok(result)
}

fn compare_incidence(
    serialized: &[ComponentPointer],
    derived: Option<&HashSet<u32>>,
    label: &str,
) -> Result<(), SubdError> {
    let mut serialized_ids = HashSet::new();

    for pointer in serialized {
        serialized_ids.insert(pointer.archive_id);
    }
    let empty = HashSet::new();
    if &serialized_ids != derived.unwrap_or(&empty) {
        return Err(unpositioned(format!(
            "SubD {label} incidence is not reciprocal"
        )));
    }
    Ok(())
}

fn resolve_all(
    types: &HashMap<u32, ComponentType>,
    pointers: &[ComponentPointer],
    expected: ComponentType,
) -> Result<(), SubdError> {
    for pointer in pointers {
        if types.get(&pointer.archive_id) != Some(&expected) {
            return Err(unpositioned(
                "SubD component pointer does not resolve within its partition",
            ));
        }
    }
    Ok(())
}

fn materialize(
    level: RawLevel,
    mirror: Option<SubdPlaneFrame>,
    scale: MillimeterScale,
    id: cadmpeg_ir::ids::SubdId,
) -> Result<SubdSurface, SubdError> {
    let mut vertex_indices = HashMap::new();

    for (index, vertex) in level.vertices.iter().enumerate() {
        let index = u32::try_from(index)
            .map_err(|_| malformed(vertex.base.source_offset, "SubD vertex index overflow"))?;
        vertex_indices.insert(vertex.base.archive_id, index);
    }
    let mut edge_indices = HashMap::new();

    for (index, edge) in level.edges.iter().enumerate() {
        let index = u32::try_from(index)
            .map_err(|_| malformed(edge.base.source_offset, "SubD edge index overflow"))?;
        edge_indices.insert(edge.base.archive_id, index);
    }
    let mut vertices = Vec::new();
    for vertex in level.vertices {
        let tag = vertex.tag.ok_or_else(|| {
            malformed(
                vertex.base.source_offset,
                "invalid materialized SubD vertex tag",
            )
        })?;
        let point = vertex.point.get();
        vertices.push(SubdVertex::from_parts(
            FinitePoint3::from_coordinates(
                crate::settings::scaled_coordinate(point.x, scale).map_err(|unscaled| {
                    unscaled.charge(malformed(
                        vertex.base.source_offset,
                        "scaled SubD vertex is invalid",
                    ))
                })?,
                crate::settings::scaled_coordinate(point.y, scale).map_err(|unscaled| {
                    unscaled.charge(malformed(
                        vertex.base.source_offset,
                        "scaled SubD vertex is invalid",
                    ))
                })?,
                crate::settings::scaled_coordinate(point.z, scale).map_err(|unscaled| {
                    unscaled.charge(malformed(
                        vertex.base.source_offset,
                        "scaled SubD vertex is invalid",
                    ))
                })?,
            ),
            tag,
            None,
        ));
    }
    let mut edges = Vec::new();
    for edge in level.edges {
        let tag = edge.tag.ok_or_else(|| {
            malformed(
                edge.base.source_offset,
                "invalid materialized SubD edge tag",
            )
        })?;
        edges.push(
            SubdEdge::from_controls(
                [
                    *vertex_indices
                        .get(&edge.vertices[0].archive_id)
                        .ok_or_else(|| {
                            malformed(edge.base.source_offset, "missing SubD edge endpoint")
                        })?,
                    *vertex_indices
                        .get(&edge.vertices[1].archive_id)
                        .ok_or_else(|| {
                            malformed(edge.base.source_offset, "missing SubD edge endpoint")
                        })?,
                ],
                edge.sharpness,
                tag,
                None,
                edge.sector_coefficients,
            )
            .map_err(|error| malformed(edge.base.source_offset, error.to_string()))?,
        );
    }
    let mut faces = Vec::new();
    for face in level.faces {
        let mut face_edges = Vec::new();
        for edge in face.edges {
            face_edges.push(SubdEdgeUse {
                edge: *edge_indices
                    .get(&edge.archive_id)
                    .ok_or_else(|| malformed(face.base.source_offset, "missing SubD face edge"))?,
                reversed: edge.direction,
            });
        }
        faces.push(
            SubdFace::from_edge_uses(face_edges)
                .map_err(|error| malformed(face.base.source_offset, error.to_string()))?,
        );
    }
    let symmetries = mirror
        .map(|plane| {
            SubdSymmetry::new(
                SubdSymmetryKind::Correspondence {},
                plane,
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
        })
        .transpose()
        .map_err(|error| malformed(level.source_offset, error.to_string()))?
        .into_iter()
        .collect();
    Ok(SubdSurface::new(
        id,
        SubdScheme::CatmullClark,
        cadmpeg_ir::subd::SubdCage::new(vertices, edges, faces, symmetries)
            .map_err(|error| malformed(level.source_offset, error.to_string()))?,
    ))
}

fn validate_partitions(partitions: [u32; 4], offset: usize) -> Result<(), SubdError> {
    if partitions[0] != 1
        || partitions[0] > partitions[1]
        || partitions[1] > partitions[2]
        || partitions[2] > partitions[3]
    {
        return Err(malformed(
            offset,
            "SubD archive-ID partitions are not contiguous and one-based",
        ));
    }
    let total_raw = partitions[3]
        .checked_sub(1)
        .ok_or_else(|| malformed(offset, "SubD partition size underflow"))?;
    let total = usize::try_from(total_raw)
        .map_err(|_| malformed(offset, "SubD partition size overflow"))?;
    if total > MAX_COMPONENTS_PER_LEVEL {
        return Err(malformed(offset, "SubD partition exceeds component cap"));
    }
    Ok(())
}

fn partition_count(start: u32, end: u32, offset: usize) -> Result<usize, SubdError> {
    usize::try_from(
        end.checked_sub(start)
            .ok_or_else(|| malformed(offset, "SubD partition underflow"))?,
    )
    .map_err(|_| malformed(offset, "SubD partition conversion overflow"))
}

fn capped_u32(reader: &mut BoundedReader<'_>, cap: usize, label: &str) -> Result<usize, SubdError> {
    let offset = reader.position();
    let value = usize::try_from(reader.u32()?)
        .map_err(|_| malformed(offset, format!("{label} conversion overflow")))?;
    if value > cap {
        return Err(malformed(offset, format!("{label} exceeds cap")));
    }
    Ok(value)
}

fn point(reader: &mut BoundedReader<'_>, label: &str) -> Result<FinitePoint3, SubdError> {
    let point_offset = reader.position();
    let values = crate::wire::read_finite_array::<3, FiniteReal>(reader, label)?;
    FinitePoint3::new(Point3::new(
        values[0].get(),
        values[1].get(),
        values[2].get(),
    ))
    .ok_or_else(|| malformed(point_offset, format!("{label} is not finite")))
}

fn read_finite_values(
    reader: &mut BoundedReader<'_>,
    count: usize,
    label: &str,
) -> Result<(), SubdError> {
    for _ in 0..count {
        crate::wire::read_finite(reader, label)?;
    }
    Ok(())
}

fn validate_sharpness(value: f64, offset: usize) -> Result<NonNegativeReal, SubdError> {
    NonNegativeReal::new(value).ok_or_else(|| malformed(offset, "SubD edge sharpness is invalid"))
}

fn read_mapping_tag(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Option<[u8; 16]>, SubdError> {
    let (parsed, _) = read_versioned_chunk(
        parent,
        archive,
        "SubD texture mapping tag",
        "SubD mapping-tag",
        ChunkFinish::Direct,
        warnings,
        |reader, minor| {
            let id = reader.array()?;
            reader.i32()?;
            if let Err(error) = read_finite_values(reader, 16, "SubD mapping transform") {
                return Ok(Err(error));
            }
            if minor >= 1 {
                reader.u32()?;
            }
            Ok(Ok(id))
        },
    )?;
    warnings.optional(parsed, None, "SubD texture mapping tag dropped")
}

#[derive(Debug, Clone, Copy)]
enum SubdSymmetryType {
    Reflect,
    Rotate { new_prototype: bool },
    ReflectAndRotate,
    Transform,
}

#[derive(Debug, Clone, Copy)]
enum SymmetryCode {
    Absent,
    Known(SubdSymmetryType),
    Invalid(u8),
}

impl SymmetryCode {
    fn parse(raw: u8) -> Self {
        match raw {
            0 => Self::Absent,
            1 => Self::Known(SubdSymmetryType::Reflect),
            2 => Self::Known(SubdSymmetryType::Rotate {
                new_prototype: false,
            }),
            113 => Self::Known(SubdSymmetryType::Rotate {
                new_prototype: true,
            }),
            3 => Self::Known(SubdSymmetryType::ReflectAndRotate),
            4 | 5 => Self::Known(SubdSymmetryType::Transform),
            other => Self::Invalid(other),
        }
    }
}

/// The symmetry a `SubDimple` states, as the neutral cage can hold it.
#[derive(Debug, Clone, Copy)]
enum StoredSymmetry {
    Absent,
    /// The equation `[a, b, c, d]` of the mirror plane.
    Reflection([f64; 4]),
    Other,
}

fn read_symmetry(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    enum_diagnostics: &mut Vec<SubdEnumDiagnostic>,
    warnings: &mut Diagnostics,
) -> Result<StoredSymmetry, SubdError> {
    let (chunk, mut reader, version) =
        versioned_chunk(parent, archive, "SubD symmetry", "SubD symmetry", 1)?;
    let symmetry_type = match SymmetryCode::parse(reader.u8()?) {
        SymmetryCode::Absent => {
            finish_anonymous_direct_chunk(parent, &chunk, &reader, &[], "SubD", warnings)?;
            return Ok(StoredSymmetry::Absent);
        }
        SymmetryCode::Invalid(raw) => {
            enum_diagnostics.push(SubdEnumDiagnostic::SymmetryType(raw));
            finish_anonymous_direct_chunk(parent, &chunk, &reader, &[], "SubD", warnings)?;
            return Ok(StoredSymmetry::Absent);
        }
        SymmetryCode::Known(symmetry_type) => symmetry_type,
    };
    reader.u32()?;
    reader.u32()?;
    reader.take(16)?;
    let (inner, mut transform, inner_version) = versioned_chunk(
        &reader,
        archive,
        "SubD symmetry transform",
        "SubD symmetry transform",
        0,
    )?;
    let mut stored = StoredSymmetry::Other;
    let mut dropped: Option<SubdError> = None;
    match symmetry_type {
        SubdSymmetryType::Reflect => {
            let equation = crate::wire::read_finite_array::<4, FiniteReal>(
                &mut transform,
                "SubD reflection plane",
            )?
            .map(FiniteReal::get);
            stored = StoredSymmetry::Reflection(equation);
        }
        SubdSymmetryType::Rotate { new_prototype } => {
            if let Err(error) = read_finite_values(&mut transform, 6, "SubD rotation axis") {
                if matches!(error, SubdError::Resource(_)) {
                    return Err(error);
                }
                dropped = Some(error);
            } else if inner_version >= 2 && !new_prototype {
                let skip_bytes =
                    4_usize
                        .checked_mul(std::mem::size_of::<f64>())
                        .ok_or_else(|| {
                            malformed(transform.position(), "SubD rotation skip overflow")
                        })?;
                transform.skip(skip_bytes)?;
            }
        }
        SubdSymmetryType::ReflectAndRotate => {
            let parsed = read_finite_values(&mut transform, 4, "SubD reflection plane")
                .and_then(|()| read_finite_values(&mut transform, 6, "SubD rotation axis"));
            if let Err(error) = parsed {
                if matches!(error, SubdError::Resource(_)) {
                    return Err(error);
                }
                dropped = Some(error);
            }
        }
        SubdSymmetryType::Transform => {
            let parsed = read_finite_values(&mut transform, 16, "SubD symmetry transform")
                .and_then(|()| {
                    if inner_version >= 2 {
                        read_finite_values(&mut transform, 4, "SubD symmetry plane")
                    } else {
                        Ok(())
                    }
                });
            if let Err(error) = parsed {
                if matches!(error, SubdError::Resource(_)) {
                    return Err(error);
                }
                dropped = Some(error);
            }
        }
    }
    if dropped.is_some() {
        transform.skip_remaining()?;
    }
    finish_anonymous_direct_chunk(&mut reader, &inner, &transform, &[], "SubD", warnings)?;
    let mut children = vec![inner.range()];
    if version >= 2 {
        let coordinate_system = reader.u8()?;
        if coordinate_system > 2 {
            enum_diagnostics.push(SubdEnumDiagnostic::SymmetryCoordinateSystem(
                coordinate_system,
            ));
        }
    }
    if version >= 3 {
        reader.u64()?;
    }
    if version >= 4 {
        children.push(read_sha1(&mut reader, archive, warnings)?);
        children.push(read_sha1(&mut reader, archive, warnings)?);
    }
    finish_anonymous_direct_chunk(parent, &chunk, &reader, &children, "SubD", warnings)?;
    if let Some(error) = dropped {
        warnings.optional(Err::<(), _>(error), None, "SubD symmetry record dropped")?;
        return Ok(StoredSymmetry::Absent);
    }
    Ok(stored)
}

fn read_subd_hash(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(), SubdError> {
    let (chunk, mut reader, _) = versioned_chunk(
        parent,
        archive,
        "SubD topology hash",
        "SubD topology-hash",
        1,
    )?;
    let mut children = Vec::new();
    if !reader.bool()? {
        reader.u8()?;
        reader.u32()?;
        children.push(read_sha1(&mut reader, archive, warnings)?);
        reader.u32()?;
        children.push(read_sha1(&mut reader, archive, warnings)?);
        reader.u32()?;
        children.push(read_sha1(&mut reader, archive, warnings)?);
    }
    finish_anonymous_direct_chunk(parent, &chunk, &reader, &children, "SubD", warnings)?;
    Ok(())
}

fn read_sha1(
    parent: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Range<usize>, SubdError> {
    let ((), range) = read_versioned_chunk(
        parent,
        archive,
        "SHA-1 hash",
        "SHA-1 record",
        ChunkFinish::Direct,
        warnings,
        |reader, _| {
            reader.take(20)?;
            Ok(())
        },
    )?;
    Ok(range)
}

fn expect_zero(reader: &mut BoundedReader<'_>, label: &str) -> Result<(), SubdError> {
    let offset = reader.position();
    if reader.u8()? == 0 {
        Ok(())
    } else {
        Err(malformed(offset, format!("{label} is not zero")))
    }
}

fn anonymous_chunk(
    reader: &BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
) -> Result<crate::chunks::Chunk, SubdError> {
    crate::chunks::anonymous_chunk(
        reader,
        archive,
        format!("expected bounded anonymous {label} chunk"),
    )
    .map_err(framing_as_subd)
}

fn versioned_chunk<'a>(
    parent: &BoundedReader<'a>,
    archive: ArchiveVersion,
    chunk_label: &str,
    version_label: &str,
    minimum: i32,
) -> Result<(crate::chunks::Chunk, BoundedReader<'a>, i32), SubdError> {
    let (chunk, reader, (major, minor)) = crate::chunks::open_versioned_anonymous(
        parent.backing_bytes(),
        parent.position(),
        parent.end(),
        archive,
        format!("expected bounded anonymous {chunk_label} chunk"),
    )
    .map_err(framing_as_subd)?;
    if major != 1 || minor < minimum {
        return Err(SubdError::UnsupportedVersion {
            offset: chunk.body().start,
            message: format!("unsupported {version_label} version {major}.{minor}"),
        });
    }
    Ok((chunk, reader, minor))
}

fn consume_anonymous(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
) -> Result<(), SubdError> {
    let _range = crate::chunks::skip_next_chunk(
        reader,
        archive,
        Some(ANONYMOUS),
        format!("expected bounded anonymous {label} chunk"),
    )
    .map_err(framing_as_subd)?;
    Ok(())
}

fn finish_payload(reader: &mut BoundedReader<'_>) -> Result<(), SubdError> {
    reader.skip_remaining().map(|_| ()).map_err(SubdError::from)
}

fn framing_as_subd(error: FramingError) -> SubdError {
    match error {
        FramingError::Structural { offset, message } => malformed(offset, message),
        other => other.into(),
    }
}

fn malformed(offset: usize, message: impl Into<String>) -> SubdError {
    SubdError::Malformed {
        offset,
        message: message.into(),
    }
}

fn unpositioned(message: impl Into<String>) -> SubdError {
    SubdError::Unpositioned {
        message: message.into(),
    }
}

#[cfg(test)]
pub(crate) mod tests;
