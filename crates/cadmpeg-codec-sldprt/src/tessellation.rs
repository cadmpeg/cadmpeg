// SPDX-License-Identifier: Apache-2.0
//! `DisplayLists` descriptor tables.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod owner_index;

use cadmpeg_ir::numeric::planar::segment::angle_in_sweep;
use cadmpeg_ir::numeric::planar::{point_segment_distance, ray_crosses, segments_intersect};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_parasolid::xt::emitted::evaluate;

use crate::brep::feature_source::FeatureSourceId;
use crate::brep::PersistentFaceIdentity;
use crate::container::{ContainerScan, Section};
use crate::declaration::schema_one_declarations;
use crate::framed_string::text_range;
use crate::sole::unanimous;
use crate::stored::millimetres;
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::OrthonormalFrame3;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{TessellationChannel, TessellationMesh};
use cadmpeg_ir::topology::{FaceBoundary, Sense};
use cadmpeg_ir::CadIr;
use std::collections::{HashMap, HashSet};

use crate::layout::display_lists_compact_face_header as compact_face;
use crate::layout::display_lists_extended_face_header as extended_face;
use crate::layout::display_lists_extended_metadata as extended_meta;
use crate::layout::display_lists_scene_source_binding as scene_src;

const SCENE_SOURCE_MARKER: &[u8] = &scene_src::MARKER_VALUE;
const EPS_DISPLAY_QUANTIZATION: f64 = 1.0e-9;
const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;
const EPS_CYLINDER_ANGLE: f64 = 1.0e-12;
const DISPLAY_QUANTIZATION_ULPS: f64 = 8.0;
// resource-cap: MAX_PLANAR_TRIM_ARC_SEGMENTS = 4
const MAX_PLANAR_TRIM_ARC_SEGMENTS: usize = 4096;
const MIN_TESSELLATION_NORMAL_ALIGNMENT: f64 = 1.0 - 1.0e-4;
const TESSELLATION_OWNER_WORK: usize = 1 << 30;

const TESSELLATION_OWNER_WORK_PER_ROW: usize = 1 << 17;

fn tessellation_owner_rows(ir: &CadIr) -> Option<usize> {
    let mut rows = ir
        .geometry
        .faces
        .len()
        .checked_add(ir.geometry.coedges.len())?;
    for mesh in &ir.model.tessellations {
        rows = rows
            .checked_add(mesh.vertex_count())?
            .checked_add(mesh.triangle_count())?;
    }
    Some(rows)
}

fn tessellation_owner_work_limit(rows: Option<usize>) -> usize {
    rows.and_then(|rows| rows.checked_mul(TESSELLATION_OWNER_WORK_PER_ROW))
        .map_or(TESSELLATION_OWNER_WORK, |work| {
            work.max(TESSELLATION_OWNER_WORK)
        })
}

fn charge_product(work: &WorkBudget, left: usize, right: usize) -> bool {
    let Some(units) = left.checked_mul(right) else {
        work.exhaust();
        return false;
    };
    work.charge_by(units)
}

fn owner_work_capped_loss(skipped: usize, work_limit: usize) -> LossNote {
    crate::loss::SldprtLossCode::TessellationOwnerWorkCapped.note(format!(
        "{skipped} DisplayLists tessellation table(s) were left without a surface owner because \
         owner assignment exceeded the local work cap TESSELLATION_OWNER_WORK ({work_limit})."
    ))
}

fn needs_surface_owner(mesh: &cadmpeg_ir::tessellation::Tessellation) -> bool {
    matches!(mesh.of, cadmpeg_ir::tessellation::Meshed::Unresolved) && mesh.vertex_count() != 0
}

#[cfg(test)]
thread_local! {
    static DISPLAY_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_display_parse_calls() {
    DISPLAY_PARSE_CALLS.with(|calls| calls.set(0));
}

#[cfg(test)]
pub(crate) fn display_parse_calls() -> usize {
    DISPLAY_PARSE_CALLS.with(std::cell::Cell::get)
}

#[derive(Debug, Clone, Copy)]
struct FaceEvaluationTolerance(f64);

impl FaceEvaluationTolerance {
    /// The evaluation tolerance of `face`.
    fn of(face: &cadmpeg_ir::topology::Face) -> Self {
        Self(face.tolerance.map_or(EPS_DISPLAY_QUANTIZATION, |stated| {
            stated.get().max(EPS_DISPLAY_QUANTIZATION)
        }))
    }

    fn get(self) -> f64 {
        self.0
    }
}

const FACE_TESSELLATION_CLASS: &[u8] = b"uoTempFaceTessData_c";

#[derive(Debug, Clone)]
pub(crate) struct Mesh {
    mesh: TessellationMesh,
    channels: Vec<TessellationChannel>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self {
            mesh: TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            channels: Vec::new(),
        }
    }
}

impl Mesh {
    fn vertex_count(&self) -> usize {
        self.mesh.vertex_count()
    }

    fn triangle_count(&self) -> usize {
        self.mesh.triangle_count()
    }

    fn strip_count(&self) -> usize {
        self.mesh.strip_lengths().len()
    }

    pub(crate) fn into_tessellation(
        self,
        id: cadmpeg_ir::ids::TessellationId,
    ) -> Result<cadmpeg_ir::tessellation::Tessellation, cadmpeg_ir::tessellation::TessellationError>
    {
        cadmpeg_ir::tessellation::Tessellation::new(id, self.mesh, self.channels)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteRange {
    start: usize,
    end: usize,
}

impl ByteRange {
    fn new(start: usize, end: usize) -> Option<Self> {
        (start <= end).then_some(Self { start, end })
    }

    pub(crate) fn start(self) -> usize {
        self.start
    }

    pub(crate) fn end(self) -> usize {
        self.end
    }

    fn truncated(self, end: usize) -> Self {
        Self {
            start: self.start,
            end: end.min(self.end).max(self.start),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DisplayFace {
    pub(crate) mesh: Mesh,
    pub(crate) table: ByteRange,
    pub(crate) metadata: ByteRange,
    pub(crate) surface_references: Vec<PersistentSurfaceReference>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PersistentSurfaceReference {
    Complete(PersistentFaceIdentity),
    SourceOnly {
        feature_source_id: FeatureSourceId,
        local_surface_id: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceTokenStatus {
    Complete,
    OpaqueTail,
    Invalid,
}

impl PersistentSurfaceReference {
    pub(crate) fn feature_source_id(&self) -> FeatureSourceId {
        match self {
            Self::Complete(identity) => identity.feature_source_id,
            Self::SourceOnly {
                feature_source_id, ..
            } => *feature_source_id,
        }
    }

    fn token_status(&self) -> SurfaceTokenStatus {
        match self {
            Self::Complete(_) => SurfaceTokenStatus::Complete,
            Self::SourceOnly { .. } => SurfaceTokenStatus::OpaqueTail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SurfaceTokenAgreement {
    Agree(PersistentFaceIdentity),
    Withhold(SurfaceTokenWithhold),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceTokenWithhold {
    Conflicting,
    OpaqueTail,
    Invalid,
}

impl SurfaceTokenAgreement {
    #[cfg(test)]
    pub(crate) fn identity(self) -> Option<PersistentFaceIdentity> {
        match self {
            Self::Agree(identity) => Some(identity),
            Self::Withhold(_) => None,
        }
    }
}

pub(crate) fn agree_surface_tokens(
    references: &[PersistentSurfaceReference],
) -> SurfaceTokenAgreement {
    if references
        .iter()
        .any(|reference| reference.token_status() == SurfaceTokenStatus::OpaqueTail)
    {
        return SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::OpaqueTail);
    }
    let mut identities = references.iter().filter_map(|reference| match reference {
        PersistentSurfaceReference::Complete(identity) => Some(identity),
        PersistentSurfaceReference::SourceOnly { .. } => None,
    });
    let Some(first) = identities.next() else {
        return SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::Invalid);
    };
    if identities.all(|identity| identity == first) {
        SurfaceTokenAgreement::Agree(first.clone())
    } else {
        SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::Conflicting)
    }
}

/// Verdict over the reused class tags standing before one known
/// display-face table. A tag candidate is the u16 at a byte offset the
/// table's gap holds, followed by the two u32 counts of that table's mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReusedTagVerdict {
    Absent,
    Admit,
    Withhold,
}

/// Length of one reused-tag probe: the u16 tag and the two u32 counts.
const REUSED_TAG_PROBE_LEN: usize = 10;

const CLASS_TAG_FAMILY_BIT: u16 = 0x8000;

const CLASS_TAG_ABSENT_HIGH: u16 = 0xffff;
const CLASS_TAG_ABSENT_LOW: u16 = 0x8000;

pub(crate) struct FaceTessIntervals {
    ranges: Vec<(usize, usize)>,
}

impl FaceTessIntervals {
    pub(crate) fn from_classes(classes: &[ClassInterval]) -> Self {
        let mut ranges: Vec<(usize, usize)> = classes
            .iter()
            .filter(|class| {
                class.name == "uoTempFaceTessData_c" && class.content.start() < class.content.end()
            })
            .map(|class| (class.content.start(), class.content.end()))
            .collect();
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        Self { ranges: merged }
    }

    #[inline]
    fn contains(&self, offset: usize) -> bool {
        let idx = self.ranges.partition_point(|&(start, _)| start <= offset);
        idx.checked_sub(1)
            .is_some_and(|prev| offset < self.ranges[prev].1)
    }
}

#[cfg(test)]
pub(crate) fn admit_reused_face_tag(
    payload: &[u8],
    face: &DisplayFace,
    previous_table_end: usize,
    classes: &[ClassInterval],
) -> ReusedTagVerdict {
    let intervals = FaceTessIntervals::from_classes(classes);
    admit_reused_face_tag_indexed(payload, face, previous_table_end, &intervals)
}

fn admit_reused_face_tag_indexed(
    payload: &[u8],
    face: &DisplayFace,
    previous_table_end: usize,
    intervals: &FaceTessIntervals,
) -> ReusedTagVerdict {
    let table_start = face.table.start();
    let Some(probe_last) = table_start.checked_sub(REUSED_TAG_PROBE_LEN) else {
        return ReusedTagVerdict::Absent;
    };
    let mut survivor = None;
    for at in previous_table_end..=probe_last {
        let Some(tag) = View::u16_le_at(payload, at) else {
            continue;
        };
        if tag & CLASS_TAG_FAMILY_BIT == 0
            || tag == CLASS_TAG_ABSENT_HIGH
            || tag == CLASS_TAG_ABSENT_LOW
        {
            continue;
        }
        let (Some(triangle_count), Some(strip_count)) = (
            at.checked_add(2)
                .and_then(|offset| View::u32_le_at(payload, offset)),
            at.checked_add(6)
                .and_then(|offset| View::u32_le_at(payload, offset)),
        ) else {
            continue;
        };
        if cadmpeg_core::decode::index_from_u32(triangle_count) != face.mesh.triangle_count()
            || cadmpeg_core::decode::index_from_u32(strip_count) != face.mesh.strip_count()
        {
            continue;
        }
        if !intervals.contains(at) {
            continue;
        }
        if survivor.is_some() {
            return ReusedTagVerdict::Withhold;
        }
        survivor = Some(tag);
    }
    match survivor {
        Some(_) => ReusedTagVerdict::Admit,
        None => ReusedTagVerdict::Absent,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PersistentJoinVerdict {
    Admit(PersistentFaceIdentity),
    Withhold(PersistentJoinWithhold),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PersistentJoinWithhold {
    ConflictingTokens,
    OpaqueTokenTail,
    InvalidTokens,
    AmbiguousReusedTag,
}

#[cfg(test)]
pub(crate) fn persistent_join_verdict(
    payload: &[u8],
    faces: &[DisplayFace],
    index: usize,
    classes: &[ClassInterval],
) -> PersistentJoinVerdict {
    let intervals = FaceTessIntervals::from_classes(classes);
    persistent_join_verdict_indexed(payload, faces, index, &intervals)
}

pub(crate) fn persistent_join_verdict_indexed(
    payload: &[u8],
    faces: &[DisplayFace],
    index: usize,
    intervals: &FaceTessIntervals,
) -> PersistentJoinVerdict {
    let Some(face) = faces.get(index) else {
        return PersistentJoinVerdict::Withhold(PersistentJoinWithhold::InvalidTokens);
    };
    let identity = match agree_surface_tokens(&face.surface_references) {
        SurfaceTokenAgreement::Agree(identity) => identity,
        SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::Conflicting) => {
            return PersistentJoinVerdict::Withhold(PersistentJoinWithhold::ConflictingTokens);
        }
        SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::OpaqueTail) => {
            return PersistentJoinVerdict::Withhold(PersistentJoinWithhold::OpaqueTokenTail);
        }
        SurfaceTokenAgreement::Withhold(SurfaceTokenWithhold::Invalid) => {
            return PersistentJoinVerdict::Withhold(PersistentJoinWithhold::InvalidTokens);
        }
    };
    let previous_table_end = index
        .checked_sub(1)
        .and_then(|previous| faces.get(previous))
        .map_or(face.table.start(), |previous| previous.table.end());
    match admit_reused_face_tag_indexed(payload, face, previous_table_end, intervals) {
        ReusedTagVerdict::Absent | ReusedTagVerdict::Admit => {
            PersistentJoinVerdict::Admit(identity)
        }
        ReusedTagVerdict::Withhold => {
            PersistentJoinVerdict::Withhold(PersistentJoinWithhold::AmbiguousReusedTag)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PersistentFaceBinding {
    pub(crate) tessellation: String,
    pub(crate) identity: PersistentFaceIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaceKeyBinding {
    pub(crate) tessellation: String,
    pub(crate) key: u32,
}

impl DisplayFace {
    pub(crate) fn feature_source_id(&self) -> Option<FeatureSourceId> {
        unanimous(
            self.surface_references
                .iter()
                .map(PersistentSurfaceReference::feature_source_id),
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ClassInterval {
    pub(crate) name: String,
    pub(crate) class_offset: usize,
    pub(crate) content: ByteRange,
    source_ids: Vec<u32>,
}

pub(crate) fn class_intervals(payload: &[u8]) -> Vec<ClassInterval> {
    let scene_finder = memchr::memmem::Finder::new(SCENE_SOURCE_MARKER);
    let mut declarations = schema_one_declarations(payload).peekable();
    let mut intervals = Vec::new();
    while let Some(declaration) = declarations.next() {
        let Some(start) = declaration.body() else {
            continue;
        };
        let end = declarations
            .peek()
            .map_or(payload.len(), |next| next.offset);
        let Some(content) = ByteRange::new(start, end) else {
            continue;
        };
        let Some(records) = payload.get(start..end) else {
            continue;
        };
        let mut source_ids = Vec::new();
        let mut cursor = 0_usize;
        while let Some(rel) = scene_finder.find(&records[cursor..]) {
            let Some(at) = cursor.checked_add(rel) else {
                break;
            };
            let Some(next_cursor) = at.checked_add(1) else {
                break;
            };
            cursor = next_cursor;
            let Some(window) = at
                .checked_add(scene_src::LEN)
                .and_then(|window_end| records.get(at..window_end))
            else {
                break;
            };
            let Some(source) =
                View::u32_le_at(window, scene_src::SOURCE_ID).filter(|source| *source != 0)
            else {
                continue;
            };
            source_ids.push(source);
        }
        intervals.push(ClassInterval {
            name: declaration.name.to_owned(),
            class_offset: declaration.offset,
            content,
            source_ids,
        });
    }
    intervals
}

fn scene_classes(payload: &[u8]) -> Vec<(u32, String)> {
    let mut classes = Vec::new();
    for class in class_intervals(payload) {
        if !matches!(
            crate::classification::native_object_class(&class.name).tree_node(),
            Some(
                crate::classification::TreeNodeRole::AmbientLight
                    | crate::classification::TreeNodeRole::DirectionalLight
                    | crate::classification::TreeNodeRole::PointLight
                    | crate::classification::TreeNodeRole::SpotLight
            )
        ) {
            continue;
        }
        for source in class.source_ids {
            classes.push((source, class.name.clone()));
        }
    }
    classes
}

pub(crate) fn scene_feature_classes(scan: &ContainerScan) -> HashMap<u32, String> {
    let mut candidates = HashMap::<u32, Option<String>>::new();
    for section in scan.sections() {
        for (source, class) in scene_classes(section.payload()) {
            candidates
                .entry(source)
                .and_modify(|existing| {
                    if existing.as_deref() != Some(class.as_str()) {
                        *existing = None;
                    }
                })
                .or_insert_with(|| Some(class));
        }
    }
    let mut resolved = HashMap::new();
    for (source, class) in candidates {
        if let Some(class) = class {
            resolved.insert(source, class);
        }
    }
    resolved
}

pub(crate) fn auxiliary_channels_are_consistent(
    strips: &[usize],
    channels: &[TessellationChannel],
) -> bool {
    let [b, c, d] = channels else { return false };
    if (b.item_size(), b.kind(), b.flags()) != (4, "sldprt:8", Some(2))
        || (c.item_size(), c.kind(), c.flags()) != (4, "sldprt:8", Some(2))
        || (d.item_size(), d.kind(), d.flags()) != (1, "sldprt:8", Some(2))
    {
        return false;
    }
    auxiliary_lanes_are_consistent(
        strips,
        [
            (usize::try_from(b.count()).ok(), b.data()),
            (usize::try_from(c.count()).ok(), c.data()),
            (usize::try_from(d.count()).ok(), d.data()),
        ],
    )
}

fn auxiliary_lanes_are_consistent(
    strips: &[usize],
    [b, c, d]: [(Option<usize>, &[u8]); 3],
) -> bool {
    let Some(endpoint_count) = strips.iter().try_fold(0usize, |total, length| {
        total.checked_add(length.checked_mul(2)?.checked_sub(2)?)
    }) else {
        return false;
    };
    let stored_list_c_matches = c.1.chunks_exact(4).len() == strips.len()
        && c.1.chunks_exact(4).zip(strips).all(|(bytes, length)| {
            length.checked_mul(2).and_then(|count| count.checked_sub(2))
                == View::u32_le_at(bytes, 0).and_then(|count| usize::try_from(count).ok())
        });
    let counts = (b.0, d.0);
    (counts == (Some(0), Some(0)) || counts == (Some(endpoint_count), Some(endpoint_count)))
        && c.0 == Some(strips.len())
        && stored_list_c_matches
        && b.1
            .chunks_exact(4)
            .all(|bytes| View::f32_le_at(bytes, 0).is_some_and(f32::is_finite))
}

struct ProbedTable {
    strips: Vec<usize>,
    vertices: Vec<Point3>,
    normals: Vec<Vector3>,
    channels: Vec<TessellationChannel>,
}

/// The `(item_size, kind, flags)` of the six descriptors of a display-list
/// table, in order (`sldprt.md` §8).
const TABLE_DESCRIPTORS: [(usize, u32, u32); 6] = [
    (4, 8, 2),
    (12, 100, 2),
    (12, 100, 2),
    (4, 8, 2),
    (4, 8, 2),
    (1, 8, 2),
];

fn probe_table(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    mut at: usize,
) -> Result<Option<(ProbedTable, usize)>, cadmpeg_core::CodecError> {
    let mut strips = Vec::new();
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut ranges = [(0_usize, 0_usize, 0_u32, 0_usize); 6];
    for (index, &(expected_size, expected_kind, expected_flags)) in
        TABLE_DESCRIPTORS.iter().enumerate()
    {
        let Some(item_size_field) = View::u32_le_at(bytes, at) else {
            return Ok(None);
        };
        let item_size = cadmpeg_core::decode::index_from_u32(item_size_field);
        let Some(kind) = at
            .checked_add(4)
            .and_then(|offset| View::u32_le_at(bytes, offset))
        else {
            return Ok(None);
        };
        let Some(flags) = at
            .checked_add(8)
            .and_then(|offset| View::u32_le_at(bytes, offset))
        else {
            return Ok(None);
        };
        if (item_size, kind, flags) != (expected_size, expected_kind, expected_flags) {
            return Ok(None);
        }
        let Some(count) = at
            .checked_add(12)
            .and_then(|offset| View::u32_le_at(bytes, offset))
            .map(cadmpeg_core::decode::index_from_u32)
        else {
            return Ok(None);
        };
        let Some(data) = at.checked_add(16) else {
            return Ok(None);
        };
        let Some(end) = item_size
            .checked_mul(count)
            .and_then(|size| data.checked_add(size))
        else {
            return Ok(None);
        };
        if end > bytes.len() {
            return Ok(None);
        }
        ranges[index] = (data, end, item_size_field, count);
        if index == 0 {
            for i in 0..count {
                let Some(length) = i
                    .checked_mul(4)
                    .and_then(|offset| data.checked_add(offset))
                    .and_then(|offset| View::u32_le_at(bytes, offset))
                else {
                    return Ok(None);
                };
                strips.push(cadmpeg_core::decode::index_from_u32(length));
            }
        } else if index == 1 {
            for i in 0..count {
                let Some(p) = i
                    .checked_mul(12)
                    .and_then(|offset| data.checked_add(offset))
                else {
                    return Ok(None);
                };
                let read = |at| {
                    View::f32_le_at(bytes, at)
                        .map(f64::from)
                        .filter(|value| value.is_finite())
                };
                let (Some(x), Some(y), Some(z)) = (
                    read(p),
                    p.checked_add(4).and_then(read),
                    p.checked_add(8).and_then(read),
                ) else {
                    return Ok(None);
                };
                let Some(vertex) = millimetres([x, y, z]) else {
                    return Ok(None);
                };
                vertices.push(vertex.get());
            }
        } else if index == 2 {
            for i in 0..count {
                let Some(p) = i
                    .checked_mul(12)
                    .and_then(|offset| data.checked_add(offset))
                else {
                    return Ok(None);
                };
                let read = |at| {
                    View::f32_le_at(bytes, at)
                        .map(f64::from)
                        .filter(|value| value.is_finite())
                };
                let (Some(x), Some(y), Some(z)) = (
                    read(p),
                    p.checked_add(4).and_then(read),
                    p.checked_add(8).and_then(read),
                ) else {
                    return Ok(None);
                };
                normals.push(Vector3::new(x, y, z));
            }
        }
        at = end;
    }
    if strips.is_empty() || vertices.is_empty() {
        return Ok(None);
    }
    let lane = |index: usize| {
        let (data, end, _, count) = ranges[index];
        (Some(count), &bytes[data..end])
    };
    if !auxiliary_lanes_are_consistent(&strips, [lane(3), lane(4), lane(5)]) {
        return Ok(None);
    }
    let Some(channel_bytes) = ranges
        .iter()
        .try_fold(0_usize, |total, &(data, end, _, _)| {
            end.checked_sub(data).and_then(|len| total.checked_add(len))
        })
    else {
        return Ok(None);
    };
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(channel_bytes),
        "copy display-list channel bytes",
    )?;
    let mut channels = Vec::with_capacity(TABLE_DESCRIPTORS.len());
    for (&(data, end, item_size_field, _), &(_, kind, flags)) in
        ranges.iter().zip(&TABLE_DESCRIPTORS)
    {
        let Ok(name) = format!("sldprt:{kind}").try_into() else {
            return Ok(None);
        };
        let Ok(channel) = TessellationChannel::new(
            cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
            item_size_field,
            name,
            Some(flags),
            bytes[data..end].to_vec(),
        ) else {
            return Ok(None);
        };
        channels.push(channel);
    }
    Ok(Some((
        ProbedTable {
            strips,
            vertices,
            normals,
            channels,
        },
        at,
    )))
}

fn parse_table(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: usize,
) -> Result<Option<(Mesh, usize)>, cadmpeg_core::CodecError> {
    let Some((
        ProbedTable {
            strips,
            vertices,
            normals,
            channels,
        },
        end,
    )) = probe_table(ctx, bytes, at)?
    else {
        return Ok(None);
    };
    let mut spans = Vec::new();
    for length in strips {
        spans.push(u32::try_from(length).map_err(|_| {
            cadmpeg_core::CodecError::malformed("display-list strip length exceeds 32 bits")
        })?);
    }
    let shading = (!normals.is_empty()).then_some(normals);
    match TessellationMesh::from_strip_lanes(vertices, shading, &spans) {
        Ok(mesh) => Ok(Some((Mesh { mesh, channels }, end))),
        Err(error) => Err(cadmpeg_core::CodecError::malformed(format_args!(
            "sldprt display-list table at byte {at}: {error}"
        ))),
    }
}

/// The mesh of the face table at `at`, in millimetres, and the offset after
/// the table. `None` where no table stands there.
pub(crate) fn face_table(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<(TessellationMesh, usize)>, cadmpeg_core::CodecError> {
    Ok(parse_table(ctx, payload, at)?.map(|(table, end)| (table.mesh, end)))
}

pub(crate) fn section_display_faces(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
) -> Result<Vec<DisplayFace>, cadmpeg_core::CodecError> {
    #[cfg(test)]
    DISPLAY_PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    let payload = section.payload();
    let mut markers = memchr::memmem::find_iter(payload, FACE_TESSELLATION_CLASS).peekable();
    let mut faces = Vec::new();
    while let Some(marker) = markers.next() {
        let Some(header) = marker.checked_add(FACE_TESSELLATION_CLASS.len()) else {
            continue;
        };
        let (Some(triangle_count), Some(strip_count)) = (
            header
                .checked_add(compact_face::TRIANGLE_COUNT)
                .and_then(|offset| View::u32_le_at(payload, offset)),
            header
                .checked_add(compact_face::STRIP_COUNT)
                .and_then(|offset| View::u32_le_at(payload, offset)),
        ) else {
            continue;
        };
        // `uoBodyPropInfo_c` declarations separate body-property groups, but
        // face descriptor tables continue after them without repeating the
        // `uoTempFaceTessData_c` declaration. Only another face declaration
        // starts a new sequence.
        let limit = markers.peek().copied().unwrap_or(payload.len());
        let Some(start) = header.checked_add(descriptor_table_offset(payload, header)) else {
            continue;
        };
        let Some(tables) = parse_table_sequence(ctx, payload, start, limit)? else {
            continue;
        };
        let [(table_start, _, first_mesh), ..] = tables.as_slice() else {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "sldprt display-face header at byte {header} states no table"
            )));
        };
        let Some((triangle_count, strip_count)) =
            (triangle_count != 0 || strip_count != 0).then_some((triangle_count, strip_count))
        else {
            continue;
        };
        let parsed_triangles = first_mesh.triangle_count();
        let parsed_strips = first_mesh.strip_count();
        if usize::try_from(triangle_count).ok() != Some(parsed_triangles)
            || usize::try_from(strip_count).ok() != Some(parsed_strips)
        {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "sldprt display-face table at byte {table_start}: header states \
                 {triangle_count} triangle(s) and {strip_count} strip(s); the parsed mesh has \
                 {parsed_triangles} triangle(s) and {parsed_strips} strip(s)"
            )));
        }
        for (start, end, mesh) in tables {
            let (Some(table), Some(metadata)) =
                (ByteRange::new(start, end), ByteRange::new(end, limit))
            else {
                continue;
            };
            faces.push(DisplayFace {
                mesh,
                table,
                metadata,
                surface_references: Vec::new(),
            });
        }
    }
    faces.sort_by_key(|face| face.table.start());
    for index in 0..faces.len() {
        let metadata_end = index
            .checked_add(1)
            .and_then(|next_index| faces.get(next_index))
            .map_or(faces[index].metadata.end(), |next| next.table.start());
        faces[index].metadata = faces[index].metadata.truncated(metadata_end);
        faces[index].surface_references =
            persistent_surface_references(ctx, payload, faces[index].metadata)?;
    }
    Ok(faces)
}

fn descriptor_table_offset(payload: &[u8], at: usize) -> usize {
    let extended = at
        .checked_add(extended_face::FORM)
        .and_then(|offset| View::u32_le_at(payload, offset))
        == Some(1)
        && at
            .checked_add(extended_face::ZERO_AT_12)
            .and_then(|offset| View::u32_le_at(payload, offset))
            == Some(0)
        && at
            .checked_add(extended_face::ZERO_AT_16)
            .and_then(|offset| View::u32_le_at(payload, offset))
            == Some(0)
        && at
            .checked_add(extended_face::FORM_TOKEN)
            .and_then(|offset| View::u32_le_at(payload, offset))
            .is_some_and(|token| token != 0)
        && at
            .checked_add(extended_face::ZERO_TAIL)
            .zip(at.checked_add(extended_face::LEN))
            .and_then(|(start, end)| payload.get(start..end))
            .is_some_and(|tail| tail.iter().all(|byte| *byte == 0));
    if extended {
        extended_face::LEN
    } else {
        compact_face::LEN
    }
}

type TableSpan = (usize, usize, Mesh);

fn parse_table_sequence(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
    limit: usize,
) -> Result<Option<Vec<TableSpan>>, cadmpeg_core::CodecError> {
    let first_start = at;
    let Some((mesh, mut at)) = parse_table(ctx, payload, at)? else {
        return Ok(None);
    };
    if at > limit {
        return Ok(None);
    }
    if mesh.vertex_count() == 0 {
        return Ok(None);
    }
    let mut meshes = Vec::new();
    meshes.push((first_start, at, mesh));
    while at.checked_add(16).is_some_and(|end| end <= limit) {
        let Some(relative) = payload[at..limit]
            .windows(4)
            .position(|window| window == [4, 0, 0, 0])
        else {
            break;
        };
        let Some(next_at) = at.checked_add(relative) else {
            break;
        };
        at = next_at;
        let start = at;
        if let Some((next, end)) = parse_table(ctx, payload, at)? {
            if end <= limit && next.vertex_count() > 0 {
                meshes.push((start, end, next));
                at = end;
            } else {
                let Some(step) = at.checked_add(4) else {
                    break;
                };
                at = step;
            }
        } else {
            let Some(step) = at.checked_add(4) else {
                break;
            };
            at = step;
        }
    }
    Ok(Some(meshes))
}

fn classify_surface_token(text: &str) -> Result<PersistentSurfaceReference, SurfaceTokenStatus> {
    let mut fields = text.trim().split(',');
    let Some(_class_name) = fields
        .next()
        .filter(|name| name.starts_with("mo") && crate::word::is_surf_id_rep_class(name))
    else {
        return Err(SurfaceTokenStatus::Invalid);
    };
    let (Some(feature_source_id), Some(local_surface_id)) = (
        fields
            .next()
            .and_then(|field| field.parse::<u32>().ok())
            .and_then(|source| FeatureSourceId::try_from(source).ok()),
        fields.next().and_then(|field| field.parse::<u32>().ok()),
    ) else {
        return Err(SurfaceTokenStatus::Invalid);
    };
    let mut trailing_fields = Vec::new();
    for field in fields {
        trailing_fields.push(field);
    }
    if trailing_fields
        .last()
        .is_some_and(|field| field.trim().is_empty())
    {
        trailing_fields.pop();
    }
    let mut numeric_fields = Some(Vec::new());
    for field in trailing_fields {
        let Ok(value) = field.parse::<i32>() else {
            numeric_fields = None;
            break;
        };
        if let Some(values) = &mut numeric_fields {
            values.push(u32::from_ne_bytes(value.to_ne_bytes()));
        }
    }
    Ok(match numeric_fields {
        Some(trailing_fields) => PersistentSurfaceReference::Complete(PersistentFaceIdentity {
            feature_source_id,
            local_id: local_surface_id,
            trailing_fields,
        }),
        None => PersistentSurfaceReference::SourceOnly {
            feature_source_id,
            local_surface_id,
        },
    })
}

fn persistent_surface_references(
    _ctx: &DecodeContext<'_>,
    payload: &[u8],
    range: ByteRange,
) -> Result<Vec<PersistentSurfaceReference>, cadmpeg_core::CodecError> {
    let payload = &payload[..range.end().min(payload.len())];
    let mut references = Vec::new();
    let mut at = range.start();
    while at < payload.len() {
        let Some(text) = text_range(payload, at) else {
            let Some(next) = at.checked_add(1) else {
                break;
            };
            at = next;
            continue;
        };
        let end = text.end;
        let raw = &payload[text];
        let count = raw.len() / 2;
        let text = match cadmpeg_core::decode::utf16le_text(raw, count, false) {
            Ok(text) => text,
            Err(cadmpeg_core::CodecError::Malformed(_)) => {
                at = end;
                continue;
            }
            Err(error) => return Err(error),
        };
        if let Ok(reference) = classify_surface_token(&text) {
            references.push(reference);
        }
        at = end;
    }
    Ok(references)
}

fn table_counts_match(payload: &[u8], at: usize, face: &DisplayFace) -> bool {
    at.checked_add(compact_face::TRIANGLE_COUNT)
        .and_then(|offset| View::u32_le_at(payload, offset))
        .map(cadmpeg_core::decode::index_from_u32)
        == Some(face.mesh.triangle_count())
        && at
            .checked_add(compact_face::STRIP_COUNT)
            .and_then(|offset| View::u32_le_at(payload, offset))
            .map(cadmpeg_core::decode::index_from_u32)
            == Some(face.mesh.strip_count())
}

fn extended_header_word(payload: &[u8], face: &DisplayFace) -> Option<u32> {
    let header = face.table.start().checked_sub(extended_face::LEN)?;
    (descriptor_table_offset(payload, header) == extended_face::LEN).then(|| {
        header
            .checked_add(extended_face::FORM_TOKEN)
            .and_then(|offset| View::u32_le_at(payload, offset))
    })?
}

fn table_header_start(payload: &[u8], face: &DisplayFace) -> usize {
    if extended_header_word(payload, face).is_some() {
        if let Some(start) = face.table.start().checked_sub(extended_face::LEN) {
            return start;
        }
    }
    face.table
        .start()
        .checked_sub(compact_face::LEN)
        .filter(|header| table_counts_match(payload, *header, face))
        .unwrap_or(face.table.start())
}

fn bounded_metadata_end(payload: &[u8], face: &DisplayFace, next: Option<&DisplayFace>) -> usize {
    next.map_or(face.metadata.end(), |next| {
        face.metadata.end().min(table_header_start(payload, next))
    })
}

pub(crate) fn display_face_key(payload: &[u8], faces: &[DisplayFace], index: usize) -> Option<u32> {
    let face = faces.get(index)?;
    let start = face.metadata.start();
    let key_end = start
        .checked_add(extended_meta::FACE_KEY)?
        .checked_add(std::mem::size_of::<u32>())?;
    let next_face = index.checked_add(1).and_then(|next| faces.get(next));
    if key_end > bounded_metadata_end(payload, face, next_face) {
        return None;
    }
    let state_offset = start.checked_add(extended_meta::STATE)?;
    if View::u32_le_at(payload, state_offset)? > 1 {
        return None;
    }
    let key_offset = start.checked_add(extended_meta::FACE_KEY)?;
    View::u32_le_at(payload, key_offset).filter(|key| *key != 0)
}

struct SurfaceCandidate<'a> {
    face: &'a FaceId,
    body: &'a cadmpeg_ir::ids::BodyId,
    surface: &'a SurfaceGeometry,
    tolerance: f64,
    inverse: cadmpeg_ir::transform::Transform,
    identity_inverse: bool,
    trim: Option<AnalyticTrim>,
    patch_boxes: Option<NurbsPatchBoxes>,
}

struct NurbsPatchBoxes {
    inverse: Option<cadmpeg_ir::transform::Transform>,
    boxes: cadmpeg_ir::eval::pole_box::SurfaceBoxes,
}

impl NurbsPatchBoxes {
    fn of(surface: &SolvedSurfaceGeometry) -> Option<Self> {
        match surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => Some(Self {
                inverse: None,
                boxes: cadmpeg_ir::eval::pole_box::SurfaceBoxes::of(nurbs)?,
            }),
            SolvedSurfaceGeometry::Transformed(placed) => {
                let SolvedSurfaceGeometry::Nurbs(nurbs) = placed.basis() else {
                    return None;
                };
                let transform = placed.transform();
                if !transform.is_proper_rigid() {
                    return None;
                }
                Some(Self {
                    inverse: Some(transform.try_inverse_affine().ok()?),
                    boxes: cadmpeg_ir::eval::pole_box::SurfaceBoxes::of(nurbs)?,
                })
            }
            _ => None,
        }
    }

    /// Whether [`surface_measure_with`] finds no measure within `tolerance`
    /// of `point` because the surface lies farther from it. A point the
    /// placement does not map is not refused here.
    fn excludes(&self, point: Point3, tolerance: f64) -> bool {
        let local = match &self.inverse {
            Some(inverse) => {
                let Some(local) = inverse.apply_point(point) else {
                    return false;
                };
                local.get()
            }
            None => point,
        };
        self.boxes.excludes(local, tolerance)
    }
}

impl SurfaceCandidate<'_> {
    fn local_point(&self, point: FinitePoint3) -> Option<Point3> {
        if self.identity_inverse {
            return Some(identity_point(point));
        }
        Some(self.inverse.apply_point(point.get())?.get())
    }
}

/// The identity transform's image of a finite point: the point, with each
/// negative zero made positive, which is what adding zero does.
fn identity_point(point: FinitePoint3) -> Point3 {
    let point = point.get();
    Point3::new(point.x + 0.0, point.y + 0.0, point.z + 0.0)
}

struct MeshSamples {
    vertices: Vec<FinitePoint3>,
    normals: Vec<FiniteVector3>,
    triangles: Vec<[u32; 3]>,
}

impl MeshSamples {
    fn of(mesh: &cadmpeg_ir::tessellation::Tessellation) -> Self {
        Self {
            vertices: mesh.vertices(),
            normals: mesh.vertex_normals(),
            triangles: mesh.triangles(),
        }
    }
}

pub(crate) fn assign_unique_surface_owners(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stored: &HashSet<BodyId>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<cadmpeg_ir::ids::TessellationId>, cadmpeg_core::CodecError> {
    let work_limit = tessellation_owner_work_limit(tessellation_owner_rows(ir));
    assign_unique_surface_owners_with_workers(
        ctx,
        ir,
        stored,
        losses,
        work_limit,
        cadmpeg_core::parallelism(),
    )
}

fn assign_unique_surface_owners_with_workers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stored: &HashSet<BodyId>,
    losses: &mut Vec<LossNote>,
    work_limit: usize,
    workers: usize,
) -> Result<Vec<cadmpeg_ir::ids::TessellationId>, cadmpeg_core::CodecError> {
    if !ir.model.tessellations.iter().any(needs_surface_owner) {
        return Ok(Vec::new());
    }
    let owners = ir.geometry.body_owners();
    let topology = TrimTopology::new(&ir.geometry);
    let work = WorkBudget::new(work_limit);
    let mut candidates = Vec::new();
    let mut body_transforms = Vec::new();
    for face in &ir.geometry.faces {
        let candidate = (|| {
            let body = owners.of_face(face)?;
            if stored.contains(body) {
                return None;
            }
            let body_transform =
                (topology.records.bodies(body.as_str())).and_then(|body| body.transform);
            let inverse = match body_transform {
                Some(transform) if transform.is_proper_rigid() => {
                    transform.try_inverse_affine().ok()?
                }
                Some(_) => return None,
                None => cadmpeg_ir::transform::Transform::identity(),
            };
            Some((
                SurfaceCandidate {
                    face: &face.id,
                    body,
                    surface: &topology.records.surfaces(face.surface.as_str())?.geometry,
                    tolerance: face
                        .tolerance
                        .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
                    inverse,
                    identity_inverse: inverse == cadmpeg_ir::transform::Transform::identity(),
                    trim: None,
                    patch_boxes: None,
                },
                body_transform,
            ))
        })();
        if let Some((mut candidate, body_transform)) = candidate {
            candidate.trim = analytic_trim(face, candidate.surface, &topology, &work);
            candidates.push(candidate);
            body_transforms.push(body_transform);
        }
    }
    let boxes = Schedule::default()
        .when(candidates.len() >= 64)
        .map(candidates.len(), |at| {
            candidates[at]
                .surface
                .solved()
                .and_then(NurbsPatchBoxes::of)
        });
    for (candidate, boxes) in candidates.iter_mut().zip(boxes) {
        candidate.patch_boxes = boxes;
    }
    let owner_index = owner_index::OwnerIndex::build(&candidates, &body_transforms);
    drop(body_transforms);

    let solves = cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default();
    let target_indices: Vec<usize> = ir
        .model
        .tessellations
        .iter()
        .enumerate()
        .filter_map(|(idx, mesh)| needs_surface_owner(mesh).then_some(idx))
        .collect();
    let mut assigned = Vec::new();
    let mut capped = 0usize;
    let apply_match = |mesh: &mut cadmpeg_ir::tessellation::Tessellation,
                       matched: MeshOwnerMatch,
                       assigned: &mut Vec<cadmpeg_ir::ids::TessellationId>|
     -> Result<(), cadmpeg_core::CodecError> {
        let MeshOwnerMatch::Matched {
            candidate_index,
            deflection,
        } = matched
        else {
            return Ok(());
        };
        let owner = &candidates[candidate_index];
        let assigned_id = mesh.id.clone();
        mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
            body: owner.body.clone(),
            faces: vec![owner.face.clone()],
        };
        if let Some(deflection) = deflection {
            mesh.set_chordal_deflection(Some(deflection))
                .map_err(|error| {
                    cadmpeg_core::CodecError::malformed(format_args!(
                        "invalid tessellation deflection: {error}"
                    ))
                })?;
        }
        assigned.push(assigned_id);
        Ok(())
    };

    let workers = workers.min(8);
    let start_serial = if workers > 1
        && target_indices.len() >= 16
        && (ir.geometry.faces.len() >= 64 || ir.model.tessellations.len() >= 64)
        && !work.exhausted()
    {
        const OWNER_WAVE: usize = 512;
        let mut committed_count = 0_usize;
        for wave in target_indices.chunks(OWNER_WAVE) {
            if work.exhausted() {
                break;
            }
            let committed =
                ctx.fork_prefix_with_work(workers, wave, &work, |ctx, work, &mesh_idx| {
                    let mesh = &ir.model.tessellations[mesh_idx];
                    find_mesh_surface_owner(ctx, mesh, &candidates, &owner_index, &solves, work)
                        .ok()
                });
            let wave_committed = committed.len();
            for (&mesh_idx, matched) in wave.iter().zip(committed) {
                apply_match(
                    &mut ir.model.tessellations[mesh_idx],
                    matched,
                    &mut assigned,
                )?;
            }
            committed_count = committed_count
                .checked_add(wave_committed)
                .ok_or_else(|| CodecError::Malformed("matched mesh count overflow".into()))?;
            if wave_committed < wave.len() {
                break;
            }
        }
        committed_count
    } else {
        0
    };

    for &mesh_idx in &target_indices[start_serial..] {
        if work.exhausted() {
            capped = capped
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("capped mesh count overflow".into()))?;
            continue;
        }
        let matched = find_mesh_surface_owner(
            ctx,
            &ir.model.tessellations[mesh_idx],
            &candidates,
            &owner_index,
            &solves,
            &work,
        )?;
        if work.exhausted() {
            capped = capped
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("capped mesh count overflow".into()))?;
            continue;
        }
        apply_match(
            &mut ir.model.tessellations[mesh_idx],
            matched,
            &mut assigned,
        )?;
    }
    if capped > 0 {
        losses.push(owner_work_capped_loss(capped, work_limit));
    }
    Ok(assigned)
}

enum MeshOwnerMatch {
    Matched {
        candidate_index: usize,
        deflection: Option<f64>,
    },
    Unmatched,
}

fn find_mesh_surface_owner(
    ctx: &DecodeContext<'_>,
    mesh: &cadmpeg_ir::tessellation::Tessellation,
    candidates: &[SurfaceCandidate<'_>],
    owner_index: &owner_index::OwnerIndex,
    solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves,
    work: &WorkBudget,
) -> Result<MeshOwnerMatch, cadmpeg_core::CodecError> {
    let samples = MeshSamples::of(mesh);
    let coordinate_scale = samples
        .vertices
        .iter()
        .flat_map(|point| [point.x.abs(), point.y.abs(), point.z.abs()])
        .fold(1.0_f64, f64::max);
    let quantization_tolerance =
        coordinate_scale * f64::from(f32::EPSILON) * DISPLAY_QUANTIZATION_ULPS
            + EPS_DISPLAY_QUANTIZATION;
    let mut scratch = owner_index::QueryScratch::default();
    let mut query_candidates = Vec::new();
    if let Some(&p0) = samples.vertices.first() {
        if !owner_index.query_exact(
            p0,
            quantization_tolerance,
            work,
            &mut scratch,
            &mut query_candidates,
        ) {
            return Ok(MeshOwnerMatch::Unmatched);
        }
    }
    let mut fitted_on_support = Vec::new();
    for &candidate_index in &query_candidates {
        let candidate = &candidates[candidate_index];
        if !work.charge() {
            break;
        }
        let tolerance = candidate.tolerance.max(quantization_tolerance);
        let Some(surface) = candidate.surface.solved() else {
            continue;
        };
        let mut fits = true;
        for point in &samples.vertices {
            if !work.charge() {
                fits = false;
                break;
            }
            let Some(local) = candidate.local_point(*point) else {
                fits = false;
                break;
            };
            if candidate
                .patch_boxes
                .as_ref()
                .is_some_and(|boxes| boxes.excludes(local, tolerance))
            {
                fits = false;
                break;
            }
            let measure = || {
                surface_measure_with(
                    ctx,
                    surface,
                    local,
                    Some(tolerance),
                    SurfaceMeasureMode::ResidualOnly,
                )
                .map(|measured| measured.map(|measure| measure.residual))
            };
            let residual = if contains_nurbs_surface(surface) {
                solves.surface_residual(ctx, surface, local, tolerance, measure)?
            } else {
                measure()?
            };
            let Some(residual) = residual else {
                fits = false;
                break;
            };
            if residual > tolerance {
                fits = false;
                break;
            }
        }
        if fits {
            fitted_on_support.push(candidate_index);
        }
    }
    if work.exhausted() {
        return Ok(MeshOwnerMatch::Unmatched);
    }
    let owners = narrow_by_boundary(
        &samples,
        candidates,
        &fitted_on_support,
        quantization_tolerance,
        work,
    );
    match owners.as_slice() {
        [owner_idx] => Ok(MeshOwnerMatch::Matched {
            candidate_index: *owner_idx,
            deflection: None,
        }),
        _ => {
            if owners.iter().any(|&candidate_index| {
                candidates[candidate_index]
                    .surface
                    .solved()
                    .is_some_and(contains_nurbs_surface)
            }) {
                return Ok(MeshOwnerMatch::Unmatched);
            }
            let approximate = approximate_surface_owner(
                ctx,
                &samples,
                candidates,
                owner_index,
                quantization_tolerance,
                work,
                &mut scratch,
            )?;
            if work.exhausted() {
                return Ok(MeshOwnerMatch::Unmatched);
            }
            Ok(match approximate {
                Some((candidate_index, deflection)) => MeshOwnerMatch::Matched {
                    candidate_index,
                    deflection: Some(deflection),
                },
                None => MeshOwnerMatch::Unmatched,
            })
        }
    }
}

fn approximate_surface_owner(
    ctx: &DecodeContext<'_>,
    mesh: &MeshSamples,
    candidates: &[SurfaceCandidate<'_>],
    owner_index: &owner_index::OwnerIndex,
    quantization_tolerance: f64,
    work: &WorkBudget,
    scratch: &mut owner_index::QueryScratch,
) -> Result<Option<(usize, f64)>, cadmpeg_core::CodecError> {
    if mesh.normals.len() != mesh.vertices.len() || mesh.normals.is_empty() {
        return Ok(None);
    }
    let identity_normals = mesh
        .normals
        .iter()
        .map(|_| std::cell::OnceCell::new())
        .collect::<Vec<_>>();
    let eval_candidate = |index: usize| -> Result<Option<(usize, f64)>, cadmpeg_core::CodecError> {
        let candidate = &candidates[index];
        let mut max_residual = 0.0_f64;
        for ((point, normal), identity_normal) in mesh
            .vertices
            .iter()
            .zip(&mesh.normals)
            .zip(&identity_normals)
        {
            if !work.charge() {
                return Ok(None);
            }
            let Some(local_point) = candidate.local_point(*point) else {
                return Ok(None);
            };
            let Some(surface) = candidate.surface.solved() else {
                return Ok(None);
            };
            let Some(measure) = surface_measure_with(
                ctx,
                surface,
                local_point,
                None,
                SurfaceMeasureMode::WithNormal,
            )?
            else {
                return Ok(None);
            };
            let residual = measure.residual;
            let Some(surface_normal) = measure.normal else {
                return Ok(None);
            };
            let local_normal = || candidate.inverse.apply_vector(normal.get())?.unit();
            let mesh_normal = if candidate.identity_inverse {
                let Some(n) = *identity_normal.get_or_init(local_normal) else {
                    return Ok(None);
                };
                n
            } else {
                let Some(n) = local_normal() else {
                    return Ok(None);
                };
                n
            };
            if surface_normal.dot(mesh_normal).abs() < MIN_TESSELLATION_NORMAL_ALIGNMENT {
                return Ok(None);
            }
            max_residual = max_residual.max(residual);
        }
        let Some(surface) = candidate.surface.solved() else {
            return Ok(None);
        };
        if is_planar_surface(surface) && max_residual > quantization_tolerance {
            return Ok(None);
        }
        Ok(Some((index, max_residual)))
    };

    let p0 = mesh.vertices[0];
    let n0 = mesh.normals[0].get();
    let seed_idx = owner_index.nearest_cylinder_seed(p0, n0, scratch);
    let mut seed_fit = match seed_idx {
        Some(idx) => eval_candidate(idx)?,
        None => None,
    };
    let seed_bound = seed_fit.map(|(_, residual)| residual);
    if work.exhausted() {
        return Ok(None);
    }
    let mut near = Vec::new();
    let Some(pruned) = owner_index.query_approx_candidates(
        p0,
        n0,
        seed_bound,
        quantization_tolerance,
        scratch,
        &mut near,
    ) else {
        work.exhaust();
        return Ok(None);
    };
    if pruned > 0 && !work.charge_by(pruned) {
        return Ok(None);
    }
    let mut fits = Vec::new();
    for index in near {
        if seed_idx == Some(index) {
            if let Some(fit) = seed_fit.take() {
                fits.push(fit);
            }
            continue;
        }
        if let Some(fit) = eval_candidate(index)? {
            fits.push(fit);
        }
    }
    if fits.is_empty() {
        return approximate_trimmed_surface_owner(
            ctx,
            mesh,
            candidates,
            quantization_tolerance,
            work,
        );
    }
    fits.sort_by(|left, right| left.1.total_cmp(&right.1));
    let best_deflection = fits[0].1;
    fits.retain(|(_, deflection)| *deflection <= best_deflection + quantization_tolerance);
    if fits.len() > 1 {
        let tied = fits.iter().map(|(index, _)| *index).collect::<Vec<_>>();
        let narrowed = narrow_by_boundary(mesh, candidates, &tied, quantization_tolerance, work);
        let narrowed = narrowed
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        fits.retain(|(index, _)| narrowed.contains(index));
    }
    let [(index, deflection), rest @ ..] = fits.as_slice() else {
        return Ok(None);
    };
    if rest
        .first()
        .is_some_and(|(_, next, ..)| *next <= *deflection + quantization_tolerance)
    {
        return Ok(None);
    }
    Ok(Some((*index, *deflection)))
}

fn approximate_trimmed_surface_owner(
    ctx: &DecodeContext<'_>,
    mesh: &MeshSamples,
    candidates: &[SurfaceCandidate<'_>],
    quantization_tolerance: f64,
    work: &WorkBudget,
) -> Result<Option<(usize, f64)>, cadmpeg_core::CodecError> {
    let mut fits = Vec::new();
    for outcome in candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            let trim = candidate.trim.as_ref()?;
            let mut max_residual = 0.0_f64;
            for point in &mesh.vertices {
                if !work.charge() {
                    return None;
                }
                let residual = match surface_measure_with(
                    ctx,
                    candidate.surface.solved()?,
                    candidate.local_point(*point)?,
                    None,
                    SurfaceMeasureMode::ResidualOnly,
                ) {
                    Ok(Some(measure)) => measure.residual,
                    Ok(None) => return None,
                    Err(limit) => return Some(Err(limit)),
                };
                max_residual = max_residual.max(residual);
            }
            if is_planar_surface(candidate.surface.solved()?)
                && max_residual > quantization_tolerance
            {
                return None;
            }
            trim.contains_mesh(mesh, candidate.inverse, quantization_tolerance, work)
                .then_some(Ok((index, max_residual)))
        })
    {
        let fit = outcome?;
        fits.push(fit);
    }
    fits.sort_by(|left, right| left.1.total_cmp(&right.1));
    let Some(first) = fits.first() else {
        return Ok(None);
    };
    let best_deflection = first.1;
    fits.retain(|(_, deflection)| *deflection <= best_deflection + quantization_tolerance);
    let [(index, deflection)] = fits.as_slice() else {
        return Ok(None);
    };
    Ok(Some((*index, *deflection)))
}

fn narrow_by_boundary(
    mesh: &MeshSamples,
    candidates: &[SurfaceCandidate<'_>],
    fitted: &[usize],
    quantization_tolerance: f64,
    work: &WorkBudget,
) -> Vec<usize> {
    if fitted.len() < 2 {
        return fitted.to_vec();
    }
    fitted
        .iter()
        .copied()
        .filter(|index| {
            let candidate = &candidates[*index];
            candidate.trim.as_ref().is_none_or(|trim| {
                trim.contains_mesh(mesh, candidate.inverse, quantization_tolerance, work)
            })
        })
        .collect()
}

fn is_planar_surface(surface: &SolvedSurfaceGeometry) -> bool {
    match surface {
        SolvedSurfaceGeometry::Plane(_) => true,
        SolvedSurfaceGeometry::Transformed(placed) => is_planar_surface(placed.basis()),
        _ => false,
    }
}

fn contains_nurbs_surface(surface: &SolvedSurfaceGeometry) -> bool {
    match surface {
        SolvedSurfaceGeometry::Nurbs(_) => true,
        SolvedSurfaceGeometry::Transformed(placed) => contains_nurbs_surface(placed.basis()),
        _ => false,
    }
}

pub(crate) fn assign_persistent_owners(
    ir: &mut CadIr,
    face_identities: &[(FaceId, PersistentFaceIdentity)],
    bindings: &[PersistentFaceBinding],
    stored: &HashSet<BodyId>,
) -> Vec<cadmpeg_ir::ids::TessellationId> {
    let face_bodies = ir.geometry.body_owners().of_faces(&ir.geometry.faces);
    let faces_by_identity = unique_by_key(
        face_identities
            .iter()
            .filter(|(face, _)| owns_display(&face_bodies, face, stored))
            .map(|(face, identity)| (identity, face)),
    );
    let identities_by_table = unique_by_key(
        bindings
            .iter()
            .map(|binding| (binding.tessellation.as_str(), &binding.identity)),
    );
    assign_owners(&mut ir.model.tessellations, &face_bodies, |table| {
        let identity = identities_by_table.get(table)?.as_ref()?;
        *faces_by_identity.get(identity)?
    })
}

pub(crate) fn assign_face_key_owners(
    ir: &mut CadIr,
    face_keys: &[(FaceId, u32)],
    bindings: &[FaceKeyBinding],
    stored: &HashSet<BodyId>,
) -> Vec<cadmpeg_ir::ids::TessellationId> {
    let face_bodies = ir.geometry.body_owners().of_faces(&ir.geometry.faces);
    let faces_by_key = unique_by_key(
        face_keys
            .iter()
            .filter(|(face, _)| owns_display(&face_bodies, face, stored))
            .map(|(face, key)| (*key, face)),
    );
    let tables_by_key = unique_by_key(
        bindings
            .iter()
            .map(|binding| (binding.key, binding.tessellation.as_str())),
    );
    let mut faces_by_table = HashMap::new();
    for (key, table) in &tables_by_key {
        if let (Some(table), Some(Some(face))) = (table, faces_by_key.get(key)) {
            faces_by_table.insert(*table, *face);
        }
    }
    assign_owners(&mut ir.model.tessellations, &face_bodies, |table| {
        faces_by_table.get(table).copied()
    })
}

/// The body of each face, as [`BodyOwners::of_faces`] gives it.
///
/// [`BodyOwners::of_faces`]: cadmpeg_ir::topology::owners::BodyOwners::of_faces
type FaceBodies<'a> = HashMap<&'a FaceId, &'a BodyId, FastBuildHasher>;

fn assign_owners<'a>(
    meshes: &mut [cadmpeg_ir::tessellation::Tessellation],
    face_bodies: &FaceBodies<'_>,
    face_of: impl Fn(&str) -> Option<&'a FaceId>,
) -> Vec<cadmpeg_ir::ids::TessellationId> {
    let mut assigned = Vec::new();
    for mesh in meshes {
        if !matches!(mesh.of, cadmpeg_ir::tessellation::Meshed::Unresolved) {
            continue;
        }
        let Some(face) = face_of(mesh.id.as_str()) else {
            continue;
        };
        let Some(&body) = face_bodies.get(&face) else {
            continue;
        };
        mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
            body: body.clone(),
            faces: vec![face.clone()],
        };
        assigned.push(mesh.id.clone());
    }
    assigned
}

fn unique_by_key<K: Eq + std::hash::Hash, V: PartialEq>(
    pairs: impl IntoIterator<Item = (K, V)>,
) -> HashMap<K, Option<V>> {
    let mut found = HashMap::new();
    for (key, value) in pairs {
        insert_consistent(&mut found, key, value);
    }
    found
}

fn owns_display(face_bodies: &FaceBodies<'_>, face: &FaceId, stored: &HashSet<BodyId>) -> bool {
    face_bodies
        .get(&face)
        .is_none_or(|body| !stored.contains(*body))
}

#[derive(Debug, Clone, Copy)]
struct PlaneFrame {
    origin: FinitePoint3,
    normal: Vector3,
    u_axis: Vector3,
}

impl PlaneFrame {
    fn new(origin: FinitePoint3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let normal = normal.unit()?;
        let proj = normal.scale(u_axis.dot(normal));
        let u_axis =
            Vector3::new(u_axis.x - proj.x, u_axis.y - proj.y, u_axis.z - proj.z).unit()?;
        Some(Self {
            origin,
            normal,
            u_axis,
        })
    }

    fn v_axis(self) -> Vector3 {
        let axis = self.normal.cross(self.u_axis);
        let length = axis.norm();
        Vector3::new(axis.x / length, axis.y / length, axis.z / length)
    }

    fn project(self, point: Point3) -> Point2 {
        let delta = point.vector_from(self.origin.get());
        Point2::new(delta.dot(self.u_axis), delta.dot(self.v_axis()))
    }
}

#[derive(Debug, Clone, Copy)]
struct CircularHole {
    center: Point2,
    radius: f64,
}

#[derive(Debug, Clone)]
enum AnalyticTrim {
    Planar(PlanarTrim),
    RuledRevolved(RuledRevolvedTrim),
}

impl AnalyticTrim {
    fn contains_mesh(
        &self,
        mesh: &MeshSamples,
        inverse_body: cadmpeg_ir::transform::Transform,
        tolerance: f64,
        work: &WorkBudget,
    ) -> bool {
        match self {
            Self::Planar(trim) => trim.contains_mesh(mesh, inverse_body, tolerance, work),
            Self::RuledRevolved(trim) => {
                work.charge_by(mesh.vertices.len())
                    && trim.contains_mesh(mesh, inverse_body, tolerance)
            }
        }
    }
}

#[derive(Debug, Clone)]
enum PlanarOuter {
    Polygon(TrimPolygon),
    Circle(CircularHole),
}

#[derive(Debug, Clone)]
enum PlanarHole {
    Polygon {
        boundary: Box<TrimPolygon>,
        triangles: Vec<[Point2; 3]>,
        bounds: Option<(Point2, Point2)>,
        triangle_boxes: Vec<(Point2, Point2)>,
    },
    Circle(CircularHole),
}

impl PlanarHole {
    fn polygon(boundary: TrimPolygon, tolerance: f64, work: &WorkBudget) -> Option<Self> {
        let triangles = triangulate_polygon(&boundary, tolerance, work)?;
        Some(Self::from_triangulated(boundary, triangles))
    }

    fn from_triangulated(boundary: TrimPolygon, triangles: Vec<[Point2; 3]>) -> Self {
        let mut triangle_boxes = Vec::with_capacity(triangles.len());
        let mut overall: Option<(Point2, Point2)> = None;
        for &tri in &triangles {
            let tri_box = triangle_bounds_2d(tri);
            triangle_boxes.push(tri_box);
            overall = Some(match overall {
                None => tri_box,
                Some((min, max)) => (
                    Point2::new(min.u.min(tri_box.0.u), min.v.min(tri_box.0.v)),
                    Point2::new(max.u.max(tri_box.1.u), max.v.max(tri_box.1.v)),
                ),
            });
        }
        Self::Polygon {
            boundary: Box::new(boundary),
            triangles,
            bounds: overall,
            triangle_boxes,
        }
    }
}

#[derive(Debug, Clone)]
struct PlanarTrim {
    frame: PlaneFrame,
    outer: Option<PlanarOuter>,
    holes: Vec<PlanarHole>,
    boundary_tolerance: f64,
}

enum HoleConstraint<'a> {
    Polygon {
        boundary: &'a TrimPolygon,
        triangles: &'a [[Point2; 3]],
        bounds: Option<(Point2, Point2)>,
        triangle_boxes: &'a [(Point2, Point2)],
    },
    Circle {
        exclusion: CircularHole,
        boundary: CircularHole,
    },
}

#[derive(Debug, Clone, Copy)]
struct RuledRevolvedTrim {
    origin: Point3,
    frame: OrthonormalFrame3,
    radius: f64,
    ratio: PositiveReal,
    slope: f64,
    min_axial: f64,
    max_axial: f64,
    angular_start: f64,
    angular_span: f64,
}

impl RuledRevolvedTrim {
    fn contains_mesh(
        self,
        mesh: &MeshSamples,
        inverse_body: cadmpeg_ir::transform::Transform,
        tolerance: f64,
    ) -> bool {
        mesh.vertices.iter().all(|point| {
            let Some(point) = inverse_body.apply_point(point.get()) else {
                return false;
            };
            let point = point.get();
            let axial = point
                .vector_from(self.origin)
                .dot(*self.frame.axis().as_raw());
            let local_radius = self.radius + axial * self.slope;
            let angular = revolved_angle(point, self.origin, &self.frame, self.ratio.get());
            axial.is_finite()
                && local_radius.is_finite()
                && axial >= self.min_axial - tolerance
                && axial <= self.max_axial + tolerance
                && angular.is_some_and(|angular| {
                    self.angular_span >= std::f64::consts::TAU - EPS_CYLINDER_ANGLE
                        || angle_in_sweep(
                            angular,
                            self.angular_start,
                            self.angular_start + self.angular_span,
                            tolerance
                                / (local_radius.abs() * self.ratio.get().min(1.0))
                                    .max(EPS_DISPLAY_QUANTIZATION),
                        )
                })
        })
    }
}

impl PlanarTrim {
    fn contains_mesh(
        &self,
        mesh: &MeshSamples,
        inverse_body: cadmpeg_ir::transform::Transform,
        tolerance: f64,
        work: &WorkBudget,
    ) -> bool {
        let tolerance = tolerance + self.boundary_tolerance;
        let outer_edges = match &self.outer {
            Some(PlanarOuter::Polygon(boundary)) => boundary.points.len(),
            Some(PlanarOuter::Circle(_)) | None => 1,
        };
        let point_edges = self.holes.iter().try_fold(outer_edges, |total, hole| {
            total.checked_add(match hole {
                PlanarHole::Polygon { boundary, .. } => boundary.points.len(),
                PlanarHole::Circle(_) => 1,
            })
        });
        let Some(point_edges) = point_edges else {
            work.exhaust();
            return false;
        };
        if !charge_product(work, mesh.vertices.len(), point_edges) {
            return false;
        }
        let mut projected = Vec::new();
        for point in &mesh.vertices {
            let Some(point) = inverse_body.apply_point(point.get()) else {
                return false;
            };
            projected.push(self.frame.project(point.get()));
        }
        let mut holes = Vec::new();
        for hole in &self.holes {
            let constraint = match hole {
                PlanarHole::Polygon {
                    boundary,
                    triangles,
                    bounds,
                    triangle_boxes,
                } => HoleConstraint::Polygon {
                    boundary,
                    triangles,
                    bounds: *bounds,
                    triangle_boxes,
                },
                PlanarHole::Circle(hole) => {
                    let Some((exclusion, boundary)) =
                        chordal_hole_constraint(*hole, &projected, tolerance)
                    else {
                        return false;
                    };
                    HoleConstraint::Circle {
                        exclusion,
                        boundary,
                    }
                }
            };
            holes.push(constraint);
        }
        if projected.iter().any(|point| {
            self.outer.as_ref().is_some_and(|outer| !match outer {
                PlanarOuter::Polygon(outer) => outer.contains(*point, tolerance),
                PlanarOuter::Circle(outer) => {
                    point_distance(*point, outer.center) <= outer.radius + tolerance
                }
            }) || holes
                .iter()
                .any(|hole| hole.contains_interior(*point, tolerance))
        }) {
            return false;
        }
        let outer_polygon = if mesh.triangles.is_empty() {
            None
        } else if let Some(PlanarOuter::Polygon(boundary)) = &self.outer {
            let Some(polygon) = CheckedPlanarPolygon::new(boundary, tolerance, work) else {
                return false;
            };
            Some(polygon)
        } else {
            None
        };
        let hole_triangles = self.holes.iter().try_fold(0usize, |total, hole| {
            total.checked_add(match hole {
                PlanarHole::Polygon { triangles, .. } => triangles.len(),
                PlanarHole::Circle(_) => 1,
            })
        });
        let Some(hole_triangles) = hole_triangles else {
            work.exhaust();
            return false;
        };
        if !charge_product(work, mesh.triangles.len(), hole_triangles) {
            return false;
        }
        for triangle in &mesh.triangles {
            let [Some(a), Some(b), Some(c)] = triangle.map(|index| {
                projected
                    .get(cadmpeg_core::decode::index_from_u32(index))
                    .copied()
            }) else {
                return false;
            };
            if let Some(polygon) = &outer_polygon {
                if !polygon.contains_triangle([a, b, c]) {
                    return false;
                }
            }
            if holes
                .iter()
                .any(|hole| hole.crosses_triangle([a, b, c], tolerance))
            {
                return false;
            }
        }
        true
    }
}

impl HoleConstraint<'_> {
    fn contains_interior(&self, point: Point2, tolerance: f64) -> bool {
        match self {
            Self::Polygon { boundary, .. } => boundary.strictly_contains(point, tolerance),
            Self::Circle { exclusion, .. } => {
                point_distance(point, exclusion.center) < exclusion.radius - tolerance
            }
        }
    }

    fn crosses_triangle(&self, triangle: [Point2; 3], tolerance: f64) -> bool {
        match self {
            Self::Polygon {
                triangles,
                bounds,
                triangle_boxes,
                ..
            } => {
                if tolerance.is_finite()
                    && tolerance >= 0.0
                    && triangle.iter().all(Point2::is_finite)
                {
                    let tri_box = triangle_bounds_2d(triangle);
                    if bounds.is_some_and(|hole_box| boxes_strictly_separated_2d(tri_box, hole_box))
                    {
                        return false;
                    }
                    return triangles.iter().zip(triangle_boxes.iter()).any(
                        |(&hole_triangle, &hole_box)| {
                            !boxes_strictly_separated_2d(tri_box, hole_box)
                                && triangles_have_positive_overlap(
                                    triangle,
                                    hole_triangle,
                                    tolerance,
                                )
                        },
                    );
                }
                triangles.iter().any(|hole_triangle| {
                    triangles_have_positive_overlap(triangle, *hole_triangle, tolerance)
                })
            }
            Self::Circle {
                exclusion,
                boundary,
            } => triangle_crosses_hole(triangle, *exclusion, *boundary, tolerance),
        }
    }
}

/// The records that every trim grammar reads.
struct TrimTopology<'a> {
    records: TopologyRecords<'a>,
    /// Largest absolute coordinate over the points, at least one.
    coordinate_scale: f64,
}

impl<'a> TrimTopology<'a> {
    fn new(geometry: &'a cadmpeg_ir::brep::Topology) -> Self {
        Self {
            records: TopologyRecords::new(geometry),
            coordinate_scale: geometry
                .points
                .iter()
                .map(|point| point.position().get())
                .flat_map(|point| [point.x.abs(), point.y.abs(), point.z.abs()])
                .fold(1.0_f64, f64::max),
        }
    }

    fn position(&self, vertex: &cadmpeg_ir::ids::VertexId) -> Option<Point3> {
        let vertex = self.records.vertices(vertex.as_str())?;
        let point = self.records.points(vertex.point.as_str())?;
        Some(point.position().get())
    }
}

fn closed_planar_circle(
    loop_: &cadmpeg_ir::topology::Loop,
    surface: &SurfaceGeometry,
    frame: PlaneFrame,
    tolerance: f64,
    topology: &TrimTopology<'_>,
) -> Option<CircularHole> {
    let records = &topology.records;
    let coedge = records.coedges(loop_.coedges()[0].as_str())?;
    let edge = records.edges(coedge.edge.as_str())?;
    if !cadmpeg_ir::topology::child_agrees(
        loop_.id.as_str(),
        coedge.id.as_str(),
        coedge.owner_loop.as_str(),
        loop_
            .coedges()
            .iter()
            .map(cadmpeg_ir::ids::CoedgeId::as_str),
    ) || loop_.coedges().len() != 1
    {
        return None;
    }
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
        &records.curves(edge.curve()?.as_str())?.geometry
    else {
        return None;
    };
    let center = circle_curve.center().get();
    let axis = *circle_curve.frame().axis().as_raw();
    let radius = circle_curve.radius().get();
    let boundary_point = topology.position(edge.start()?)?;
    let end_point = topology.position(edge.end()?)?;
    if radius <= tolerance
        || axis.dot(frame.normal).abs() < 1.0 - EPS_AXIS_ALIGNMENT
        || surface.solved()?.signed_distance(center)?.abs() > tolerance
        || surface.solved()?.signed_distance(boundary_point)?.abs() > tolerance
        || boundary_point.distance(end_point) > tolerance
        || (boundary_point.distance(center) - radius).abs() > tolerance
    {
        return None;
    }
    Some(CircularHole {
        center: frame.project(center),
        radius,
    })
}

#[derive(Clone, Copy)]
struct BoundaryTolerance {
    tolerance: f64,
    sampling_tolerance: f64,
}

#[cfg(test)]
fn planar_boundary_samples(
    curve: &CurveGeometry,
    start: Point3,
    end: Point3,
    surface: &SurfaceGeometry,
    frame: PlaneFrame,
    limits: BoundaryTolerance,
) -> Option<(Vec<Point2>, f64)> {
    planar_boundary_samples_with_range(
        curve,
        BoundarySpan {
            param_range: None,
            sense: Sense::Forward,
            start,
            end,
        },
        surface,
        frame,
        limits,
    )
}

#[derive(Clone, Copy)]
struct BoundarySpan {
    param_range: Option<[f64; 2]>,
    sense: Sense,
    start: Point3,
    end: Point3,
}

fn planar_boundary_samples_with_range(
    curve: &CurveGeometry,
    span: BoundarySpan,
    surface: &SurfaceGeometry,
    frame: PlaneFrame,
    limits: BoundaryTolerance,
) -> Option<(Vec<Point2>, f64)> {
    let BoundarySpan {
        param_range,
        sense,
        start,
        end,
    } = span;
    let BoundaryTolerance {
        tolerance,
        sampling_tolerance,
    } = limits;
    let (arc, axis) = match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
            return Some((vec![frame.project(start)], 0.0));
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let (reference, transverse) = perpendicular_basis(circle_curve.frame());
            let radius = circle_curve.radius().get();
            (
                PlanarArc {
                    center: circle_curve.center().get(),
                    first_direction: reference,
                    second_direction: transverse,
                    first_radius: radius,
                    second_radius: radius,
                },
                *circle_curve.frame().axis().as_raw(),
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => (
            PlanarArc {
                center: ellipse_curve.center().get(),
                first_direction: *ellipse_curve.frame().reference().as_raw(),
                second_direction: *ellipse_curve.frame().binormal().as_raw(),
                first_radius: ellipse_curve.major_radius().get(),
                second_radius: ellipse_curve.minor_radius().get(),
            },
            *ellipse_curve.frame().axis().as_raw(),
        ),
        _ => return None,
    };
    if axis.dot(frame.normal).abs() < 1.0 - EPS_AXIS_ALIGNMENT
        || arc.first_radius <= tolerance
        || arc.second_radius <= tolerance
        || surface.solved()?.signed_distance(arc.center)?.abs() > tolerance
    {
        return None;
    }
    let endpoint_tolerance = tolerance.max(sampling_tolerance);
    let (start_parameter, span) = if let Some(range) = param_range {
        let [t_start, t_end] = sense.along(range);
        let span = t_end - t_start;
        if !span.is_finite()
            || span.abs() <= EPS_CYLINDER_ANGLE
            || span.abs() > std::f64::consts::TAU + EPS_CYLINDER_ANGLE
            || arc.point_at(t_start).distance(start) > endpoint_tolerance
            || arc.point_at(t_end).distance(end) > endpoint_tolerance
        {
            return None;
        }
        (t_start, span)
    } else {
        let start_parameter = ellipse_parameter(
            start,
            arc.center,
            arc.first_direction,
            arc.second_direction,
            arc.first_radius,
            arc.second_radius,
            endpoint_tolerance,
        )?;
        let end_parameter = ellipse_parameter(
            end,
            arc.center,
            arc.first_direction,
            arc.second_direction,
            arc.first_radius,
            arc.second_radius,
            endpoint_tolerance,
        )?;
        (
            start_parameter,
            shortest_arc_span(start_parameter, end_parameter)?,
        )
    };
    arc.samples(
        start_parameter,
        span,
        surface,
        frame,
        BoundaryTolerance {
            tolerance,
            sampling_tolerance,
        },
    )
}

#[derive(Clone, Copy)]
struct PlanarArc {
    center: Point3,
    first_direction: Vector3,
    second_direction: Vector3,
    first_radius: f64,
    second_radius: f64,
}

impl PlanarArc {
    fn point_at(self, parameter: f64) -> Point3 {
        self.center
            .translated(self.first_direction, self.first_radius * parameter.cos())
            .translated(self.second_direction, self.second_radius * parameter.sin())
    }

    fn samples(
        self,
        start_parameter: f64,
        span: f64,
        surface: &SurfaceGeometry,
        frame: PlaneFrame,
        limits: BoundaryTolerance,
    ) -> Option<(Vec<Point2>, f64)> {
        let BoundaryTolerance {
            tolerance,
            sampling_tolerance,
        } = limits;
        let radius = self.first_radius.max(self.second_radius);
        let (segments, boundary_tolerance) = planar_arc_segments(span, radius, sampling_tolerance)?;
        let solved_surface = surface.solved()?;
        let mut points = Vec::new();
        for index in 0..segments {
            let (Some(index_value), Some(segment_value)) = (
                cadmpeg_core::convert::f64_from_index(index),
                cadmpeg_core::convert::f64_from_index(segments),
            ) else {
                return None;
            };
            let parameter = start_parameter + span * index_value / segment_value;
            let point = self.point_at(parameter);
            if solved_surface
                .signed_distance(point)
                .is_none_or(|distance| distance.abs() > tolerance)
            {
                return None;
            }
            points.push(frame.project(point));
        }
        Some((points, boundary_tolerance))
    }
}

fn ellipse_parameter(
    point: Point3,
    center: Point3,
    major_direction: Vector3,
    minor_direction: Vector3,
    major_radius: f64,
    minor_radius: f64,
    tolerance: f64,
) -> Option<f64> {
    let delta = point.vector_from(center);
    let cosine = delta.dot(major_direction) / major_radius;
    let sine = delta.dot(minor_direction) / minor_radius;
    let normalization = cosine.hypot(sine);
    (normalization.is_finite()
        && (normalization - 1.0).abs() <= tolerance / major_radius.min(minor_radius))
    .then_some(sine.atan2(cosine).rem_euclid(std::f64::consts::TAU))
}

fn shortest_arc_span(start: f64, end: f64) -> Option<f64> {
    let forward = (end - start).rem_euclid(std::f64::consts::TAU);
    let span = if forward <= std::f64::consts::PI {
        forward
    } else {
        forward - std::f64::consts::TAU
    };
    (span.abs() > EPS_CYLINDER_ANGLE && span.abs() < std::f64::consts::PI - EPS_CYLINDER_ANGLE)
        .then_some(span)
}

fn planar_arc_segments(span: f64, radius: f64, tolerance: f64) -> Option<(usize, f64)> {
    if !span.is_finite() {
        return None;
    }
    let half_chord = (0.5 * (tolerance / radius)).min(1.0).sqrt();
    let maximum_span = 4.0 * half_chord.asin();
    let requested = if maximum_span.is_finite() && maximum_span > EPS_CYLINDER_ANGLE {
        cadmpeg_core::convert::truncate_f64_to_usize((span.abs() / maximum_span).ceil())
            .unwrap_or(MAX_PLANAR_TRIM_ARC_SEGMENTS)
    } else {
        MAX_PLANAR_TRIM_ARC_SEGMENTS
    };
    let segments = requested.clamp(1, MAX_PLANAR_TRIM_ARC_SEGMENTS);
    let actual_span = span.abs() / cadmpeg_core::convert::f64_from_index(segments)?;
    let sine = (actual_span / 4.0).sin();
    Some((segments, (radius * sine) * (2.0 * sine)))
}

fn planar_trim(
    face: &cadmpeg_ir::topology::Face,
    surface: &SurfaceGeometry,
    topology: &TrimTopology<'_>,
    work: &WorkBudget,
) -> Option<PlanarTrim> {
    let records = &topology.records;
    let frame = plane_frame(surface.solved()?)?;
    let tolerance = FaceEvaluationTolerance::of(face).get();
    let sampling_tolerance = tolerance.max(
        topology.coordinate_scale * f64::from(f32::EPSILON) * DISPLAY_QUANTIZATION_ULPS
            + EPS_DISPLAY_QUANTIZATION,
    );
    let mut polygons = Vec::new();
    let mut circles = Vec::new();
    let mut boundary_tolerance = 0.0_f64;
    for loop_id in face.loops.boundary()? {
        let loop_ = records.loops(loop_id.as_str())?;
        if !cadmpeg_ir::topology::child_agrees(
            face.id.as_str(),
            loop_.id.as_str(),
            loop_.face.as_str(),
            face.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str),
        ) || loop_.coedges().is_empty()
            || loop_.vertices().next().is_some()
        {
            return None;
        }
        if loop_.coedges().len() == 1 {
            let circle = closed_planar_circle(loop_, surface, frame, tolerance, topology)?;
            circles.push(circle);
            continue;
        }

        let mut polygon = Vec::new();
        let mut first_start = None;
        let mut previous_end = None;
        for coedge_id in loop_.coedges() {
            let coedge = records.coedges(coedge_id.as_str())?;
            let edge = records.edges(coedge.edge.as_str())?;
            if !cadmpeg_ir::topology::child_agrees(
                loop_.id.as_str(),
                coedge.id.as_str(),
                coedge.owner_loop.as_str(),
                loop_
                    .coedges()
                    .iter()
                    .map(cadmpeg_ir::ids::CoedgeId::as_str),
            ) {
                return None;
            }
            let (start, end) = edge.ends.as_ref()?.along(coedge.sense);
            let start = topology.position(start)?;
            let end = topology.position(end)?;
            if surface.solved()?.signed_distance(start)?.abs() > tolerance
                || surface.solved()?.signed_distance(end)?.abs() > tolerance
                || previous_end.is_some_and(|previous: Point3| previous.distance(start) > tolerance)
            {
                return None;
            }
            let (samples, sample_tolerance) = planar_boundary_samples_with_range(
                &records.curves(edge.curve()?.as_str())?.geometry,
                BoundarySpan {
                    param_range: edge
                        .param_range()
                        .map(cadmpeg_ir::scalar::FiniteVector::get),
                    sense: coedge.sense,
                    start,
                    end,
                },
                surface,
                frame,
                crate::tessellation::BoundaryTolerance {
                    tolerance,
                    sampling_tolerance,
                },
            )?;
            polygon.extend(samples);
            boundary_tolerance = boundary_tolerance.max(sample_tolerance);
            first_start.get_or_insert(start);
            previous_end = Some(end);
        }
        if previous_end?.distance(first_start?) > tolerance {
            return None;
        }
        polygons.push(polygon);
    }
    let (outer, holes) = if polygons.is_empty() {
        if circles.is_empty() {
            return None;
        }
        if !charge_product(work, circles.len(), circles.len()) {
            return None;
        }
        let (outer, holes) = circular_outer_and_holes(&circles, tolerance)?;
        let mut planar_holes = Vec::new();
        for hole in holes {
            planar_holes.push(PlanarHole::Circle(hole));
        }
        (PlanarOuter::Circle(outer), planar_holes)
    } else {
        let mut polygons = polygons
            .into_iter()
            .map(TrimPolygon::new)
            .collect::<Vec<_>>();
        if polygons.len() > 1
            && !polygons.iter().all(|polygon| {
                charge_product(work, polygon.points.len(), polygon.points.len())
                    && polygon.is_simple(sampling_tolerance)
            })
        {
            return None;
        }
        let mut outer_index = None;
        for (index, outer) in polygons.iter().enumerate() {
            let mut contains_all = true;
            for (inner_index, inner) in polygons.iter().enumerate() {
                if index == inner_index {
                    continue;
                }
                if !polygon_inside_polygon(inner, outer, sampling_tolerance, work)? {
                    contains_all = false;
                    break;
                }
            }
            if contains_all {
                for circle in &circles {
                    if !work.charge_by(outer.points.len()) {
                        return None;
                    }
                    if !circle_inside_polygon(&outer.points, *circle, sampling_tolerance) {
                        contains_all = false;
                        break;
                    }
                }
            }
            if contains_all && outer_index.replace(index).is_some() {
                return None;
            }
        }
        let outer_index = outer_index?;
        let outer_trim = polygons.remove(outer_index);
        let polygon_holes = polygons;
        for (index, left) in polygon_holes.iter().enumerate() {
            let rest = index
                .checked_add(1)
                .and_then(|next| polygon_holes.get(next..))?;
            for right in rest {
                if polygons_overlap(left, right, sampling_tolerance, work)? {
                    return None;
                }
            }
            for circle in &circles {
                if !work.charge_by(left.points.len())
                    || circle_overlaps_polygon(*circle, &left.points, sampling_tolerance)
                {
                    return None;
                }
            }
        }
        for (index, left) in circles.iter().enumerate() {
            if !work.charge_by(circles.len()) {
                return None;
            }
            let rest = index.checked_add(1).and_then(|next| circles.get(next..))?;
            for right in rest {
                if point_distance(left.center, right.center)
                    < left.radius + right.radius - sampling_tolerance
                {
                    return None;
                }
            }
        }
        let mut holes = Vec::new();
        for circle in circles {
            holes.push(PlanarHole::Circle(circle));
        }
        for polygon in polygon_holes {
            holes.push(PlanarHole::polygon(polygon, sampling_tolerance, work)?);
        }
        (PlanarOuter::Polygon(outer_trim), holes)
    };
    Some(PlanarTrim {
        frame,
        outer: Some(outer),
        holes,
        boundary_tolerance,
    })
}

fn planar_hole_trim(
    face: &cadmpeg_ir::topology::Face,
    surface: &SurfaceGeometry,
    topology: &TrimTopology<'_>,
) -> Option<PlanarTrim> {
    let records = &topology.records;
    let frame = plane_frame(surface.solved()?)?;
    let tolerance = FaceEvaluationTolerance::of(face).get();
    let mut has_polygon_loop = false;
    for loop_id in face.loops.boundary()? {
        let loop_ = records.loops(loop_id.as_str())?;
        has_polygon_loop |= loop_.coedges().len() > 1;
    }
    if !has_polygon_loop {
        return None;
    }
    let mut holes = Vec::new();
    for loop_id in face.loops.boundary()? {
        let loop_ = records.loops(loop_id.as_str())?;
        if loop_.face == face.id && loop_.coedges().len() == 1 && loop_.vertices().next().is_none()
        {
            if let Some(circle) = closed_planar_circle(loop_, surface, frame, tolerance, topology) {
                holes.push(PlanarHole::Circle(circle));
            }
        }
    }
    (!holes.is_empty()).then_some(PlanarTrim {
        frame,
        outer: None,
        holes,
        boundary_tolerance: 0.0,
    })
}

fn ruled_revolved_trim(
    face: &cadmpeg_ir::topology::Face,
    surface: &SurfaceGeometry,
    topology: &TrimTopology<'_>,
) -> Option<RuledRevolvedTrim> {
    let records = &topology.records;
    let (origin, frame, radius, ratio, slope, half_angle) = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => (
            cylinder.origin().get(),
            *cylinder.frame(),
            cylinder.radius().get(),
            PositiveReal::ONE,
            0.0,
            None,
        ),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
            let half_angle = cone.half_angle().get();
            (
                cone.origin().get(),
                *cone.frame(),
                cone.radius().get(),
                cone.ratio(),
                half_angle.tan(),
                Some(half_angle),
            )
        }
        _ => return None,
    };
    let axis = *frame.axis().as_raw();
    if radius <= EPS_DISPLAY_QUANTIZATION || !slope.is_finite() {
        return None;
    }
    let Some(
        FaceBoundary::Unspecified([loop_id])
        | FaceBoundary::Classified {
            outer: loop_id,
            inner: [],
        },
    ) = face.loops.boundary()
    else {
        return None;
    };
    let loop_ = records.loops(loop_id.as_str())?;
    if !cadmpeg_ir::topology::child_agrees(
        face.id.as_str(),
        loop_.id.as_str(),
        loop_.face.as_str(),
        face.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str),
    ) || loop_.coedges().is_empty()
        || loop_.vertices().next().is_some()
    {
        return None;
    }
    let solved = surface.solved()?;
    let tolerance = FaceEvaluationTolerance::of(face).get();
    let (reference, transverse) = perpendicular_basis(&frame);
    let mut axial_bounds = None::<(f64, f64)>;
    let mut angles = Vec::new();
    let mut arc_sweeps = Vec::new();
    for coedge_id in loop_.coedges() {
        let coedge = records.coedges(coedge_id.as_str())?;
        if !cadmpeg_ir::topology::child_agrees(
            loop_.id.as_str(),
            coedge.id.as_str(),
            coedge.owner_loop.as_str(),
            loop_
                .coedges()
                .iter()
                .map(cadmpeg_ir::ids::CoedgeId::as_str),
        ) {
            return None;
        }
        let edge = records.edges(coedge.edge.as_str())?;
        let curve = &records.curves(edge.curve()?.as_str())?.geometry;
        let arc_for_range = match curve {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                let direction = *line_curve.direction().as_raw();
                match half_angle {
                    None => {
                        if direction.dot(axis).abs() < 1.0 - EPS_AXIS_ALIGNMENT {
                            return None;
                        }
                    }
                    Some(half_angle) => {
                        if (ratio.get() - 1.0).abs() <= EPS_AXIS_ALIGNMENT
                            && (direction.dot(axis).abs() - half_angle.cos()).abs()
                                > EPS_AXIS_ALIGNMENT
                        {
                            return None;
                        }
                        let (p0, p1) = match edge.ends.as_ref() {
                            Some(ends) => (
                                topology.position(&ends.start)?,
                                topology.position(&ends.end)?,
                            ),
                            None => {
                                let o = line_curve.origin().get();
                                (o, o.translated(direction, 1.0))
                            }
                        };
                        let mid = Point3::new(
                            0.5 * (p0.x + p1.x),
                            0.5 * (p0.y + p1.y),
                            0.5 * (p0.z + p1.z),
                        );
                        for pt in [p0, mid, p1] {
                            if solved
                                .signed_distance(pt)
                                .is_none_or(|d| d.abs() > tolerance)
                            {
                                return None;
                            }
                        }
                    }
                }
                None
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) if half_angle.is_some() => {
                if nurbs.degree() != 1
                    || nurbs.periodic()
                    || nurbs.pole_rows().count() != 2
                    || nurbs.control_points().iter().any(|point| {
                        solved
                            .signed_distance(point.get())
                            .is_none_or(|distance| distance.abs() > tolerance)
                    })
                {
                    return None;
                }
                None
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
                let center = circle_curve.center().get();
                let curve_axis = circle_curve.frame().axis().as_raw();
                let curve_radius = circle_curve.radius().get();
                let center_delta = center.vector_from(origin);
                let center_axial = center_delta.dot(axis);
                let expected_radius = (radius + center_axial * slope).abs();
                let center_axial_vec = axis.scale(center_axial);
                let radial_delta = Vector3::new(
                    center_delta.x - center_axial_vec.x,
                    center_delta.y - center_axial_vec.y,
                    center_delta.z - center_axial_vec.z,
                );
                let radial_ok = half_angle.is_none() || radial_delta.norm() <= tolerance;
                if (ratio.get() - 1.0).abs() > EPS_AXIS_ALIGNMENT
                    || curve_axis.dot(axis).abs() < 1.0 - EPS_AXIS_ALIGNMENT
                    || !radial_ok
                    || (curve_radius - expected_radius).abs() > tolerance
                {
                    return None;
                }
                let (c_ref, c_trans) = perpendicular_basis(circle_curve.frame());
                Some((
                    PlanarArc {
                        center,
                        first_direction: c_ref,
                        second_direction: c_trans,
                        first_radius: curve_radius,
                        second_radius: curve_radius,
                    },
                    *curve_axis,
                ))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))
                if half_angle.is_some() =>
            {
                let center = ellipse_curve.center().get();
                let curve_axis = ellipse_curve.frame().axis().as_raw();
                let major_direction = *ellipse_curve.frame().reference().as_raw();
                let major_radius = ellipse_curve.major_radius().get();
                let minor_radius = ellipse_curve.minor_radius().get();
                let center_delta = center.vector_from(origin);
                let center_axial = center_delta.dot(axis);
                let center_axial_vec = axis.scale(center_axial);
                let center_radial = Vector3::new(
                    center_delta.x - center_axial_vec.x,
                    center_delta.y - center_axial_vec.y,
                    center_delta.z - center_axial_vec.z,
                );
                let expected_radius = (radius + center_axial * slope).abs();
                let reference_aligned = major_direction.dot(reference).abs();
                let transverse_aligned = major_direction.dot(transverse).abs();
                let aligned_radii = if reference_aligned >= 1.0 - EPS_AXIS_ALIGNMENT {
                    (major_radius - expected_radius).abs() <= tolerance
                        && (minor_radius - expected_radius * ratio.get()).abs() <= tolerance
                } else if transverse_aligned >= 1.0 - EPS_AXIS_ALIGNMENT {
                    (major_radius - expected_radius * ratio.get()).abs() <= tolerance
                        && (minor_radius - expected_radius).abs() <= tolerance
                } else {
                    false
                };
                if curve_axis.dot(axis).abs() < 1.0 - EPS_AXIS_ALIGNMENT
                    || major_radius <= tolerance
                    || minor_radius <= tolerance
                    || center_radial.norm() > tolerance
                    || !aligned_radii
                {
                    return None;
                }
                Some((
                    PlanarArc {
                        center,
                        first_direction: major_direction,
                        second_direction: *ellipse_curve.frame().binormal().as_raw(),
                        first_radius: major_radius,
                        second_radius: minor_radius,
                    },
                    *curve_axis,
                ))
            }
            _ => return None,
        };
        if let (Some((arc, curve_axis)), Some(range)) = (arc_for_range, edge.param_range()) {
            let [lower, upper] = range.get();
            let span = (upper - lower).abs();
            if span >= std::f64::consts::TAU - EPS_CYLINDER_ANGLE {
                arc_sweeps.push((0.0, std::f64::consts::TAU));
            } else if span > EPS_CYLINDER_ANGLE {
                let a_start = revolved_angle(arc.point_at(lower), origin, &frame, ratio.get())?;
                if curve_axis.dot(axis) >= 0.0 {
                    arc_sweeps.push((a_start, span));
                } else {
                    arc_sweeps.push(((a_start - span).rem_euclid(std::f64::consts::TAU), span));
                }
            }
        }
        for vertex_id in edge.vertices() {
            let point = topology.position(vertex_id)?;
            if solved.signed_distance(point)?.abs() > tolerance {
                return None;
            }
            let axial = point.vector_from(origin).dot(axis);
            let angle = revolved_angle(point, origin, &frame, ratio.get())?;
            if !axial.is_finite() || !angle.is_finite() {
                return None;
            }
            axial_bounds = Some(match axial_bounds {
                Some((min_axial, max_axial)) => (min_axial.min(axial), max_axial.max(axial)),
                None => (axial, axial),
            });
            angles.push(angle);
        }
    }
    let (min_axial, max_axial) = axial_bounds?;
    let (angular_start, angular_span) =
        merge_arc_sweeps(&arc_sweeps).or_else(|| circular_interval(&mut angles))?;
    (max_axial - min_axial > tolerance).then_some(RuledRevolvedTrim {
        origin,
        frame,
        radius,
        ratio,
        slope,
        min_axial,
        max_axial,
        angular_start,
        angular_span,
    })
}

fn merge_arc_sweeps(sweeps: &[(f64, f64)]) -> Option<(f64, f64)> {
    if sweeps.is_empty() {
        return None;
    }
    let tau = std::f64::consts::TAU;
    let mut intervals = Vec::with_capacity(sweeps.len());
    for &(start, span) in sweeps {
        if span >= tau - EPS_CYLINDER_ANGLE {
            return Some((0.0, tau));
        }
        let start = f64::rem_euclid(start, tau);
        let end = start + span;
        if end <= tau {
            intervals.push((start, end));
        } else {
            intervals.push((start, tau));
            intervals.push((0.0, end - tau));
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in intervals {
        match merged.last_mut() {
            Some(last) if s <= last.1 + EPS_CYLINDER_ANGLE => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    match merged.as_slice() {
        [(start, end)] => Some((*start, (*end - *start).min(tau))),
        [(start0, end0), (start1, end1)]
            if *start0 <= EPS_CYLINDER_ANGLE && *end1 >= tau - EPS_CYLINDER_ANGLE =>
        {
            Some((*start1, (tau - *start1 + *end0).min(tau)))
        }
        _ => None,
    }
}

fn perpendicular_basis(frame: &OrthonormalFrame3) -> (Vector3, Vector3) {
    let divided = |vector: Vector3| {
        let length = vector.norm();
        Vector3::new(vector.x / length, vector.y / length, vector.z / length)
    };
    let axis = *frame.axis().as_raw();
    let reference = *frame.reference().as_raw();
    let axial_ref = axis.scale(reference.dot(axis));
    let reference = divided(Vector3::new(
        reference.x - axial_ref.x,
        reference.y - axial_ref.y,
        reference.z - axial_ref.z,
    ));
    (reference, divided(axis.cross(reference)))
}

fn revolved_angle(
    point: Point3,
    origin: Point3,
    frame: &OrthonormalFrame3,
    ratio: f64,
) -> Option<f64> {
    let (reference, transverse) = perpendicular_basis(frame);
    let delta = point.vector_from(origin);
    let angle = (delta.dot(transverse) / ratio).atan2(delta.dot(reference));
    angle
        .is_finite()
        .then_some(angle.rem_euclid(std::f64::consts::TAU))
}

fn circular_interval(angles: &mut Vec<f64>) -> Option<(f64, f64)> {
    angles.retain(|angle| angle.is_finite());
    if angles.is_empty() {
        return None;
    }
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|left, right| (*left - *right).abs() <= EPS_CYLINDER_ANGLE);
    if let [first, .., last] = angles[..] {
        if first + std::f64::consts::TAU - last <= EPS_CYLINDER_ANGLE {
            angles.pop();
        }
    }
    if angles.len() == 1 {
        return Some((angles[0], std::f64::consts::TAU));
    }
    let (largest_gap_index, largest_gap) = (0..angles.len())
        .map(|index| {
            let next_index = index
                .checked_add(1)
                .filter(|&next| next < angles.len())
                .unwrap_or(0);
            let next = angles[next_index];
            let gap = if next_index == 0 {
                next + std::f64::consts::TAU - angles[index]
            } else {
                next - angles[index]
            };
            (index, gap)
        })
        .max_by(|left, right| left.1.total_cmp(&right.1))?;
    let start_index = largest_gap_index
        .checked_add(1)
        .filter(|&next| next < angles.len())
        .unwrap_or(0);
    let start = angles[start_index];
    Some((start, std::f64::consts::TAU - largest_gap))
}

fn analytic_trim(
    face: &cadmpeg_ir::topology::Face,
    surface: &SurfaceGeometry,
    topology: &TrimTopology<'_>,
    work: &WorkBudget,
) -> Option<AnalyticTrim> {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => {
            planar_trim(face, surface, topology, work)
                .or_else(|| planar_hole_trim(face, surface, topology))
                .map(AnalyticTrim::Planar)
        }
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_),
        ) => ruled_revolved_trim(face, surface, topology).map(AnalyticTrim::RuledRevolved),
        _ => None,
    }
}

fn plane_frame(surface: &SolvedSurfaceGeometry) -> Option<PlaneFrame> {
    let (origin, normal, u_axis) = match surface {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            let origin = plane_surface.origin();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            (origin, *normal, *u_axis)
        }
        SolvedSurfaceGeometry::Transformed(placed) if placed.transform().is_proper_rigid() => {
            let basis = plane_frame(placed.basis())?;
            let transform = placed.transform();
            (
                transform.apply_point(basis.origin.get())?,
                transform.apply_vector(basis.normal)?.get(),
                transform.apply_vector(basis.u_axis)?.get(),
            )
        }
        _ => return None,
    };
    PlaneFrame::new(origin, normal, u_axis)
}

fn point_distance(left: Point2, right: Point2) -> f64 {
    (left.u - right.u).hypot(left.v - right.v)
}

fn signed_area_twice(left: Point2, middle: Point2, right: Point2) -> f64 {
    (middle.u - left.u) * (right.v - middle.v) - (middle.v - left.v) * (right.u - middle.u)
}

#[derive(Debug, Clone)]
struct SweptEdge {
    index: usize,
    start: Point2,
    end: Point2,
    u: (f64, f64),
    v: (f64, f64),
}

impl SweptEdge {
    fn of(polygon: &[Point2]) -> Vec<Self> {
        let mut edges = polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .enumerate()
            .map(|(index, (&start, &end))| Self {
                index,
                start,
                end,
                u: (start.u.min(end.u), start.u.max(end.u)),
                v: (start.v.min(end.v), start.v.max(end.v)),
            })
            .collect::<Vec<_>>();
        edges.sort_by(|left, right| left.u.0.total_cmp(&right.u.0));
        edges
    }

    fn reached<'a>(&self, later: &'a [Self], tolerance: f64) -> impl Iterator<Item = &'a Self> {
        let limit = self.u.1 + tolerance;
        later.iter().take_while(move |other| other.u.0 <= limit)
    }

    fn meets(&self, other: &Self, tolerance: f64) -> bool {
        other.v.0 <= self.v.1 + tolerance
            && self.v.0 <= other.v.1 + tolerance
            && segments_intersect(self.start, self.end, other.start, other.end, tolerance)
    }
}

fn is_simple_polygon(polygon: &[Point2], edges: &[SweptEdge], tolerance: f64) -> bool {
    if polygon.len() < 3
        || cadmpeg_ir::numeric::planar::polygon_area_twice(polygon)
            .is_none_or(|area| area.get().abs() <= tolerance * tolerance)
    {
        return false;
    }
    let adjacent = |left: usize, right: usize| {
        let (low, high) = (left.min(right), left.max(right));
        high.checked_sub(low) == Some(1) || (low == 0 && high.checked_add(1) == Some(polygon.len()))
    };
    edges.iter().enumerate().all(|(place, edge)| {
        place
            .checked_add(1)
            .and_then(|next| edges.get(next..))
            .is_some_and(|rest| {
                edge.reached(rest, tolerance)
                    .all(|other| adjacent(edge.index, other.index) || !edge.meets(other, tolerance))
            })
    })
}

fn triangulate_polygon(
    boundary: &TrimPolygon,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<Vec<[Point2; 3]>> {
    let polygon = boundary.points.as_slice();
    let size = polygon.len();
    if size < 3 || !charge_product(work, size, size) || !boundary.is_simple(tolerance) {
        return None;
    }
    let orientation = cadmpeg_ir::numeric::planar::polygon_area_twice(polygon)?
        .get()
        .signum();
    let finite_tol = tolerance.is_finite() && tolerance >= 0.0;
    let last = size.checked_sub(1)?;
    let mut prev: Vec<usize> = (0..size)
        .map(|i| i.checked_sub(1).unwrap_or(last))
        .collect();
    let mut next: Vec<usize> = (0..size)
        .map(|i| i.checked_add(1).filter(|&n| n < size).unwrap_or(0))
        .collect();
    let turn = |p: usize, c: usize, n: usize| {
        let (previous, current, following) = (polygon[p], polygon[c], polygon[n]);
        let scale = point_distance(previous, current).max(point_distance(current, following));
        let cross = signed_area_twice(previous, current, following);
        (
            cross.is_finite() && orientation * cross > tolerance * scale,
            cross,
        )
    };
    let mut reflex: Vec<usize> = Vec::new();
    let mut slot: Vec<Option<usize>> = polygon.iter().map(|_| None).collect();
    let update_reflex = |i: usize,
                         before: usize,
                         after: usize,
                         list: &mut Vec<usize>,
                         slot: &mut [Option<usize>]| {
        let include = before != i && !turn(before, i, after).0;
        if let Some(at) = slot[i] {
            if !include {
                list.swap_remove(at);
                if at < list.len() {
                    slot[list[at]] = Some(at);
                }
                slot[i] = None;
            }
        } else if include {
            slot[i] = Some(list.len());
            list.push(i);
        }
    };
    for i in 0..size {
        update_reflex(i, prev[i], next[i], &mut reflex, &mut slot);
    }
    let mut blocked: Vec<Option<(usize, usize)>> = polygon.iter().map(|_| None).collect();
    let mut triangles = Vec::with_capacity(size.checked_sub(2)?);
    let mut head = 0;
    for remaining in (4..=size).rev() {
        let mut ear = None;
        let mut position = head;
        'ears: for _ in 0..remaining {
            if !work.charge() {
                return None;
            }
            let previous_idx = prev[position];
            let next_idx = next[position];
            let (convex, _) = turn(previous_idx, position, next_idx);
            if convex {
                let stale = blocked[position].is_none_or(|(blocker, end)| next[blocker] != end);
                if stale {
                    if !work.charge_by(reflex.len().max(1)) {
                        return None;
                    }
                    let previous = polygon[previous_idx];
                    let current = polygon[position];
                    let following = polygon[next_idx];
                    let triangle = [previous, current, following];
                    let triangle_box = PolygonBox::new(&triangle, tolerance);
                    let diag_min_u = previous.u.min(following.u);
                    let diag_max_u = previous.u.max(following.u);
                    let diag_min_v = previous.v.min(following.v);
                    let diag_max_v = previous.v.max(following.v);
                    let diag_blocked = |a: usize, b: usize| {
                        if a == previous_idx
                            || a == position
                            || a == next_idx
                            || b == previous_idx
                            || b == position
                            || b == next_idx
                        {
                            return false;
                        }
                        let edge_start = polygon[a];
                        let edge_end = polygon[b];
                        if finite_tol
                            && (edge_start.u.min(edge_end.u) > diag_max_u + tolerance
                                || diag_min_u > edge_start.u.max(edge_end.u) + tolerance
                                || edge_start.v.min(edge_end.v) > diag_max_v + tolerance
                                || diag_min_v > edge_start.v.max(edge_end.v) + tolerance)
                        {
                            return false;
                        }
                        segments_intersect(previous, following, edge_start, edge_end, tolerance)
                    };
                    blocked[position] = reflex.iter().copied().find_map(|r| {
                        let point = polygon[r];
                        let inside = r != previous_idx
                            && r != position
                            && r != next_idx
                            && !triangle_box
                                .as_ref()
                                .is_some_and(|bounds| bounds.excludes(point))
                            && polygon_strictly_contains(&triangle, point, tolerance);
                        if inside || diag_blocked(r, next[r]) {
                            Some((r, next[r]))
                        } else if diag_blocked(prev[r], r) {
                            Some((prev[r], r))
                        } else {
                            None
                        }
                    });
                }
                if blocked[position].is_none() {
                    ear = Some(position);
                    break 'ears;
                }
            }
            position = next[position];
        }
        let i = ear?;
        let before = prev[i];
        let after = next[i];
        triangles.push([polygon[before], polygon[i], polygon[after]]);
        if i == head {
            head = after;
        }
        next[before] = after;
        prev[after] = before;
        next[i] = i;
        update_reflex(i, i, i, &mut reflex, &mut slot);
        for neighbor in [before, after] {
            blocked[neighbor] = None;
            update_reflex(
                neighbor,
                prev[neighbor],
                next[neighbor],
                &mut reflex,
                &mut slot,
            );
        }
    }
    let [first, second, third] = [polygon[head], polygon[next[head]], polygon[prev[head]]];
    let scale = point_distance(first, second)
        .max(point_distance(second, third))
        .max(point_distance(third, first));
    if signed_area_twice(first, second, third)
        .abs()
        .partial_cmp(&(tolerance * scale))
        != Some(std::cmp::Ordering::Greater)
    {
        return None;
    }
    triangles.push([first, second, third]);
    Some(triangles)
}

const SEGMENT_BOX_MARGIN: f64 = 1.0e-9;

fn polygon_boundary_within(polygon: &[Point2], point: Point2, tolerance: f64) -> bool {
    edges_within(polygon, 0..polygon.len(), point, tolerance)
}

/// [`polygon_boundary_within`] over the edges of `polygon` that start at
/// `edges`. No distance is within a negative or NaN tolerance, so no edge is
/// measured for one.
fn next_wrapped(index: usize, len: usize) -> Option<usize> {
    index.checked_add(1)?.checked_rem(len)
}

fn edges_within(
    polygon: &[Point2],
    edges: impl IntoIterator<Item = usize>,
    point: Point2,
    tolerance: f64,
) -> bool {
    if tolerance.is_nan() || tolerance < 0.0 {
        return false;
    }
    edges.into_iter().any(|index| {
        let start = polygon[index];
        let Some(end) =
            next_wrapped(index, polygon.len()).and_then(|next| polygon.get(next).copied())
        else {
            return false;
        };
        match [point, start, end].map(FinitePoint2::new) {
            [Some(finite_point), Some(finite_start), Some(finite_end)] => {
                !segment_box_excludes(point, start, end, tolerance)
                    && point_segment_distance(finite_point, finite_start, finite_end) <= tolerance
            }
            _ => false,
        }
    })
}

fn segment_box_excludes(point: Point2, start: Point2, end: Point2, tolerance: f64) -> bool {
    let scale = [point.u, point.v, start.u, start.v, end.u, end.v]
        .into_iter()
        .fold(tolerance.abs(), |scale, value| scale.max(value.abs()));
    let reach = tolerance + SEGMENT_BOX_MARGIN * scale;
    point.u - start.u.max(end.u) > reach
        || start.u.min(end.u) - point.u > reach
        || point.v - start.v.max(end.v) > reach
        || start.v.min(end.v) - point.v > reach
}

fn polygon_contains(polygon: &[Point2], point: Point2, tolerance: f64) -> bool {
    polygon_boundary_within(polygon, point, tolerance)
        || crossings_odd(polygon, 0..polygon.len(), point)
}

fn crossings_odd(
    polygon: &[Point2],
    edges: impl IntoIterator<Item = usize>,
    point: Point2,
) -> bool {
    edges.into_iter().fold(false, |inside, index| {
        let Some(end) =
            next_wrapped(index, polygon.len()).and_then(|next| polygon.get(next).copied())
        else {
            return inside;
        };
        inside ^ ray_crosses(point, polygon[index], end)
    })
}

const MIN_BANDED_POLYGON_EDGES: usize = 16;
// resource-cap: MAX_BAND_LISTINGS_PER_EDGE = N
const MAX_BAND_LISTINGS_PER_EDGE: usize = 8;
const MIN_EDGE_BANDS: usize = 4;
const MIN_INDEXED_POLYGON_SCALE: f64 = 1.0e-200;

#[derive(Debug, Clone)]
struct TrimPolygon {
    points: Vec<Point2>,
    bands: Option<EdgeBands>,
    edges: Vec<SweptEdge>,
    bounds: Option<(Point2, Point2)>,
    convex: bool,
    simple_at: std::sync::OnceLock<(u64, bool)>,
}

fn edge_indices<I: Iterator<Item = usize>>(
    len: usize,
    band: Option<I>,
) -> impl Iterator<Item = usize> {
    enum Indices<I> {
        Band(I),
        All(std::ops::Range<usize>),
    }
    impl<I: Iterator<Item = usize>> Iterator for Indices<I> {
        type Item = usize;
        fn next(&mut self) -> Option<usize> {
            match self {
                Self::Band(iter) => iter.next(),
                Self::All(range) => range.next(),
            }
        }
    }
    match band {
        Some(iter) => Indices::Band(iter),
        None => Indices::All(0..len),
    }
}

impl TrimPolygon {
    fn new(points: Vec<Point2>) -> Self {
        Self {
            bands: EdgeBands::new(&points),
            edges: SweptEdge::of(&points),
            bounds: polygon_bounds(&points),
            convex: polygon_is_convex(&points),
            points,
            simple_at: std::sync::OnceLock::new(),
        }
    }

    fn is_simple(&self, tolerance: f64) -> bool {
        let key = tolerance.to_bits();
        let test = || is_simple_polygon(&self.points, &self.edges, tolerance);
        let cached = self.simple_at.get_or_init(|| (key, test()));
        if cached.0 == key {
            cached.1
        } else {
            test()
        }
    }

    fn charge_containment(&self, point: Point2, tolerance: f64, work: &WorkBudget) -> Option<()> {
        let read = self
            .bands
            .as_ref()
            .and_then(|bands| bands.near(point, tolerance))
            .map_or(self.points.len(), |edges| edges.len());
        work.charge_by(read.max(1)).then_some(())
    }

    fn boundary_within(&self, point: Point2, tolerance: f64) -> bool {
        let edges = edge_indices(
            self.points.len(),
            self.bands
                .as_ref()
                .and_then(|bands| bands.near(point, tolerance)),
        );
        edges_within(&self.points, edges, point, tolerance)
    }

    fn contains(&self, point: Point2, tolerance: f64) -> bool {
        self.boundary_within(point, tolerance) || self.crossings_odd(point)
    }

    fn strictly_contains(&self, point: Point2, tolerance: f64) -> bool {
        self.crossings_odd(point) && !self.boundary_within(point, tolerance)
    }

    fn crossings_odd(&self, point: Point2) -> bool {
        let edges = edge_indices(
            self.points.len(),
            self.bands
                .as_ref()
                .and_then(|bands| bands.at(point))
                .map(|edges| edges.iter().copied()),
        );
        crossings_odd(&self.points, edges, point)
    }
}

// resource-cap: MAX_BOXED_POLYGON_SCALE = N
const MAX_BOXED_POLYGON_SCALE: f64 = 1.0e150;

struct PolygonBox {
    minimum: Point2,
    maximum: Point2,
    scale: f64,
    tolerance: f64,
}

impl PolygonBox {
    fn new(polygon: &[Point2], tolerance: f64) -> Option<Self> {
        let (minimum, maximum) = polygon_bounds(polygon)?;
        let scale = [minimum.u, minimum.v, maximum.u, maximum.v]
            .into_iter()
            .fold(tolerance.abs(), |scale, value| scale.max(value.abs()));
        (tolerance.is_finite()
            && (MIN_INDEXED_POLYGON_SCALE..MAX_BOXED_POLYGON_SCALE).contains(&scale))
        .then_some(Self {
            minimum,
            maximum,
            scale,
            tolerance,
        })
    }

    /// Whether `point` lies beyond the box, so the polygon neither contains
    /// it nor has an edge within the tolerance of it.
    fn excludes(&self, point: Point2) -> bool {
        let scale = self.scale.max(point.u.abs()).max(point.v.abs());
        if !point.is_finite() || scale >= MAX_BOXED_POLYGON_SCALE {
            return false;
        }
        let reach = self.tolerance.abs() + 2.0 * SEGMENT_BOX_MARGIN * scale;
        point.u > self.maximum.u + reach
            || point.u < self.minimum.u - reach
            || point.v > self.maximum.v + reach
            || point.v < self.minimum.v - reach
    }
}

#[derive(Debug, Clone)]
struct EdgeBands {
    v_min: f64,
    band_height: f64,
    scale: f64,
    last_band: usize,
    starts: Vec<usize>,
    edges: Vec<usize>,
}

impl EdgeBands {
    fn new(polygon: &[Point2]) -> Option<Self> {
        let count = polygon.len();
        if count < MIN_BANDED_POLYGON_EDGES {
            return None;
        }
        let (minimum, maximum) = polygon_bounds(polygon)?;
        let scale = [minimum.u, minimum.v, maximum.u, maximum.v]
            .into_iter()
            .fold(0.0_f64, |scale, value| scale.max(value.abs()));
        if scale < MIN_INDEXED_POLYGON_SCALE {
            return None;
        }
        let listing_limit = count.checked_mul(MAX_BAND_LISTINGS_PER_EDGE)?;
        let mut band_count = count;
        while band_count >= MIN_EDGE_BANDS {
            let band_height =
                (maximum.v - minimum.v) / cadmpeg_core::convert::f64_from_index(band_count)?;
            if !band_height.is_normal() {
                return None;
            }
            let bands = Self {
                v_min: minimum.v,
                band_height,
                scale,
                last_band: band_count.checked_sub(1)?,
                starts: Vec::new(),
                edges: Vec::new(),
            };
            if let Some(bands) = bands.list(polygon, listing_limit) {
                return Some(bands);
            }
            band_count /= 4;
        }
        None
    }

    fn list(mut self, polygon: &[Point2], listing_limit: usize) -> Option<Self> {
        let mut listings = Vec::new();
        for index in 0..polygon.len() {
            let (low, high) = self.edge_span(polygon, index);
            let span = high.checked_sub(low).and_then(|diff| diff.checked_add(1))?;
            if listings
                .len()
                .checked_add(span)
                .is_none_or(|total| total > listing_limit)
            {
                return None;
            }
            listings.extend((low..=high).map(|band| (band, index)));
        }
        listings.sort_unstable();
        let end_band = self.last_band.checked_add(1)?;
        self.starts = (0..=end_band)
            .map(|band| listings.partition_point(|&(listed, _)| listed < band))
            .collect();
        self.edges = listings.into_iter().map(|(_, index)| index).collect();
        Some(self)
    }

    fn edge_span(&self, polygon: &[Point2], index: usize) -> (usize, usize) {
        let start = polygon[index].v;
        let next_index = index
            .checked_add(1)
            .filter(|&next| next < polygon.len())
            .unwrap_or(0);
        let end = polygon[next_index].v;
        (self.band(start.min(end)), self.band(start.max(end)))
    }

    fn band(&self, v: f64) -> usize {
        let last = self.last_band;
        let position = ((v - self.v_min) / self.band_height).floor();
        if position.is_nan() || position <= 0.0 {
            return 0;
        }
        cadmpeg_core::convert::truncate_f64_to_usize(position).map_or(last, |band| band.min(last))
    }

    fn at(&self, point: Point2) -> Option<&[usize]> {
        if !point.is_finite() {
            return None;
        }
        let band = self.band(point.v);
        let next_band = band.checked_add(1)?;
        Some(&self.edges[self.starts[band]..self.starts[next_band]])
    }

    fn near(
        &self,
        point: Point2,
        tolerance: f64,
    ) -> Option<impl ExactSizeIterator<Item = usize> + '_> {
        if !point.is_finite() || !tolerance.is_finite() {
            return None;
        }
        let scale = [point.u, point.v]
            .into_iter()
            .fold(self.scale.max(tolerance.abs()), |scale, value| {
                scale.max(value.abs())
            });
        let reach = tolerance.abs() + 2.0 * SEGMENT_BOX_MARGIN * scale;
        let first = self.starts[self.band(point.v - reach)];
        let last_band = self.band(point.v + reach).checked_add(1)?;
        let last = self.starts[last_band];
        Some(self.edges[first..last].iter().copied())
    }
}

struct CheckedPlanarPolygon<'a> {
    boundary: &'a TrimPolygon,
    tolerance: f64,
    work: &'a WorkBudget,
}

impl<'a> CheckedPlanarPolygon<'a> {
    fn new(boundary: &'a TrimPolygon, tolerance: f64, work: &'a WorkBudget) -> Option<Self> {
        let length = boundary.points.len();
        if !charge_product(work, length, length) {
            return None;
        }
        boundary.is_simple(tolerance).then_some(Self {
            boundary,
            tolerance,
            work,
        })
    }

    fn contains_triangle(&self, triangle: [Point2; 3]) -> bool {
        let Self {
            boundary,
            tolerance,
            work,
        } = *self;
        if triangle
            .iter()
            .any(|point| FinitePoint2::new(*point).is_none())
        {
            return false;
        }
        let points = &boundary.points;
        if boundary.convex {
            return charge_product(work, 3, points.len())
                && triangle
                    .iter()
                    .all(|point| boundary.contains(*point, tolerance));
        }
        for edge in 0..3 {
            let start = triangle[edge];
            let next_edge = edge.checked_add(1).filter(|&next| next < 3).unwrap_or(0);
            let end = triangle[next_edge];
            let du = end.u - start.u;
            let dv = end.v - start.v;
            let length_squared = du * du + dv * dv;
            if !length_squared.is_finite() {
                return false;
            }
            if length_squared == 0.0 {
                continue;
            }
            if !work.charge_by(points.len()) {
                return false;
            }
            let mut cuts = vec![0.0_f64, 1.0];
            for (index, point) in points.iter().enumerate() {
                let next_index = index
                    .checked_add(1)
                    .filter(|&next| next < points.len())
                    .unwrap_or(0);
                let next = points[next_index];
                let pu = point.u - start.u;
                let pv = point.v - start.v;
                let projected = (pu * du + pv * dv) / length_squared;
                if !projected.is_finite() {
                    return false;
                }
                if (0.0..=1.0).contains(&projected) {
                    cuts.push(projected);
                }
                let eu = next.u - point.u;
                let ev = next.v - point.v;
                let denominator = du * ev - dv * eu;
                if !denominator.is_finite() {
                    return false;
                }
                if denominator == 0.0 {
                    continue;
                }
                let along_triangle = (pu * ev - pv * eu) / denominator;
                let along_boundary = (pu * dv - pv * du) / denominator;
                if !along_triangle.is_finite() || !along_boundary.is_finite() {
                    return false;
                }
                if (0.0..=1.0).contains(&along_triangle) && (0.0..=1.0).contains(&along_boundary) {
                    cuts.push(along_triangle);
                }
            }
            cuts.sort_by(f64::total_cmp);
            if !charge_product(work, cuts.len(), points.len()) {
                return false;
            }
            for interval in cuts.windows(2) {
                let parameter = interval[0] + (interval[1] - interval[0]) / 2.0;
                if !boundary.contains(
                    Point2::new(start.u + parameter * du, start.v + parameter * dv),
                    tolerance,
                ) {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
fn polygon_contains_triangle(boundary: &[Point2], triangle: [Point2; 3], tolerance: f64) -> bool {
    let work = WorkBudget::new(usize::MAX);
    let boundary = TrimPolygon::new(boundary.to_vec());
    CheckedPlanarPolygon::new(&boundary, tolerance, &work)
        .is_some_and(|polygon| polygon.contains_triangle(triangle))
}

fn polygon_strictly_contains(polygon: &[Point2], point: Point2, tolerance: f64) -> bool {
    crossings_odd(polygon, 0..polygon.len(), point)
        && !polygon_boundary_within(polygon, point, tolerance)
}

fn triangle_bounds_2d([a, b, c]: [Point2; 3]) -> (Point2, Point2) {
    (
        Point2::new(a.u.min(b.u).min(c.u), a.v.min(b.v).min(c.v)),
        Point2::new(a.u.max(b.u).max(c.u), a.v.max(b.v).max(c.v)),
    )
}

fn boxes_strictly_separated_2d(
    (first_min, first_max): (Point2, Point2),
    (second_min, second_max): (Point2, Point2),
) -> bool {
    let scale = [
        first_min.u.abs(),
        first_min.v.abs(),
        first_max.u.abs(),
        first_max.v.abs(),
        second_min.u.abs(),
        second_min.v.abs(),
        second_max.u.abs(),
        second_max.v.abs(),
        1.0,
    ]
    .into_iter()
    .fold(0.0_f64, f64::max);
    let clearance = SEGMENT_BOX_MARGIN * scale;
    second_min.u - first_max.u > clearance
        || first_min.u - second_max.u > clearance
        || second_min.v - first_max.v > clearance
        || first_min.v - second_max.v > clearance
}

fn polygon_is_convex(boundary: &[Point2]) -> bool {
    let mut orientation = 0.0;
    for index in 0..boundary.len() {
        let next_index = index
            .checked_add(1)
            .filter(|&next| next < boundary.len())
            .unwrap_or(0);
        let next_next_index = next_index
            .checked_add(1)
            .filter(|&next| next < boundary.len())
            .unwrap_or(0);
        let turn = signed_area_twice(
            boundary[index],
            boundary[next_index],
            boundary[next_next_index],
        );
        if !turn.is_finite() {
            return false;
        }
        if turn != 0.0 {
            if orientation != 0.0 && orientation * turn < 0.0 {
                return false;
            }
            orientation = turn.signum();
        }
    }
    orientation != 0.0
}

fn polygon_bounds(polygon: &[Point2]) -> Option<(Point2, Point2)> {
    let mut minimum = *polygon.first()?;
    let mut maximum = minimum;
    for point in polygon {
        if !point.is_finite() {
            return None;
        }
        minimum.u = minimum.u.min(point.u);
        minimum.v = minimum.v.min(point.v);
        maximum.u = maximum.u.max(point.u);
        maximum.v = maximum.v.max(point.v);
    }
    Some((minimum, maximum))
}

fn polygon_inside_polygon(
    inner: &TrimPolygon,
    outer: &TrimPolygon,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<bool> {
    let Some((first, rest)) = inner.points.split_first() else {
        return Some(true);
    };
    outer.charge_containment(*first, tolerance, work)?;
    if !outer.contains(*first, tolerance) {
        return Some(false);
    }
    if tolerance.is_finite() && tolerance >= 0.0 && outer.convex {
        if let Some((minimum, maximum)) = inner.bounds {
            let corners = [
                minimum,
                Point2::new(minimum.u, maximum.v),
                maximum,
                Point2::new(maximum.u, minimum.v),
            ];
            let mut contained = true;
            for corner in corners {
                outer.charge_containment(corner, tolerance, work)?;
                if !outer.strictly_contains(corner, tolerance) {
                    contained = false;
                    break;
                }
            }
            if contained {
                return Some(true);
            }
        }
    }
    for point in rest {
        outer.charge_containment(*point, tolerance, work)?;
        if !outer.contains(*point, tolerance) {
            return Some(false);
        }
    }
    Some(!boundaries_meet(inner, outer, tolerance, work)?)
}

fn boundaries_meet(
    first: &TrimPolygon,
    second: &TrimPolygon,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<bool> {
    let (mut first, mut second) = (first.edges.as_slice(), second.edges.as_slice());
    while let (Some(left), Some(right)) = (first.first(), second.first()) {
        if !work.charge() {
            return None;
        }
        let (edge, others) = if left.u.0.total_cmp(&right.u.0).is_le() {
            first = &first[1..];
            (left, second)
        } else {
            second = &second[1..];
            (right, first)
        };
        for other in edge.reached(others, tolerance) {
            if !work.charge() {
                return None;
            }
            if edge.meets(other, tolerance) {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn polygons_overlap(
    first: &TrimPolygon,
    second: &TrimPolygon,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<bool> {
    if tolerance.is_finite() && tolerance >= 0.0 {
        if let Some(((first_min, first_max), (second_min, second_max))) =
            first.bounds.zip(second.bounds)
        {
            if first_max.u + tolerance < second_min.u
                || second_max.u + tolerance < first_min.u
                || first_max.v + tolerance < second_min.v
                || second_max.v + tolerance < first_min.v
            {
                return work.charge().then_some(false);
            }
        }
    }
    if boundaries_meet(first, second, tolerance, work)? {
        return Some(true);
    }
    for (inner, outer) in [(first, second), (second, first)] {
        for point in &inner.points {
            outer.charge_containment(*point, tolerance, work)?;
            if outer.strictly_contains(*point, tolerance) {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn triangles_have_positive_overlap(
    first: [Point2; 3],
    second: [Point2; 3],
    tolerance: f64,
) -> bool {
    for triangle in [first, second] {
        for index in 0..triangle.len() {
            let start = triangle[index];
            let next = match index {
                0 => 1,
                1 => 2,
                _ => 0,
            };
            let end = triangle[next];
            let length = point_distance(start, end);
            if !length.is_finite() || length <= f64::EPSILON {
                return false;
            }
            let axis = Point2::new((start.v - end.v) / length, (end.u - start.u) / length);
            let first_projection = triangle_projection(first, axis);
            let second_projection = triangle_projection(second, axis);
            let overlap = first_projection.1.min(second_projection.1)
                - first_projection.0.max(second_projection.0);
            if !overlap.is_finite() || overlap <= tolerance {
                return false;
            }
        }
    }
    true
}

fn triangle_projection(triangle: [Point2; 3], axis: Point2) -> (f64, f64) {
    triangle
        .into_iter()
        .map(|point| point.u * axis.u + point.v * axis.v)
        .fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(minimum, maximum), value| (minimum.min(value), maximum.max(value)),
        )
}

fn convex_polygon_contains(polygon: &[Point2], point: Point2, tolerance: f64) -> bool {
    let mut sign = 0.0_f64;
    for index in 0..polygon.len() {
        let start = polygon[index];
        let Some(end) =
            next_wrapped(index, polygon.len()).and_then(|next| polygon.get(next).copied())
        else {
            return false;
        };
        let cross = signed_area_twice(start, end, point);
        if match [point, start, end].map(FinitePoint2::new) {
            [Some(point), Some(start), Some(end)] => {
                point_segment_distance(point, start, end) <= tolerance
            }
            _ => false,
        } {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

fn polygon_edge_distances(
    polygon: &[Point2],
    center: Point2,
) -> impl Iterator<Item = Option<f64>> + '_ {
    (0..polygon.len()).map(move |index| {
        let end = next_wrapped(index, polygon.len()).and_then(|next| polygon.get(next).copied())?;
        match [center, polygon[index], end].map(FinitePoint2::new) {
            [Some(point), Some(start), Some(end)] => {
                Some(point_segment_distance(point, start, end))
            }
            _ => None,
        }
    })
}

fn circle_inside_polygon(polygon: &[Point2], hole: CircularHole, tolerance: f64) -> bool {
    polygon_contains(polygon, hole.center, tolerance)
        && polygon_edge_distances(polygon, hole.center)
            .all(|distance| distance.is_some_and(|distance| distance >= hole.radius - tolerance))
}

fn circle_inside_circle(outer: CircularHole, inner: CircularHole, tolerance: f64) -> bool {
    point_distance(outer.center, inner.center) + inner.radius <= outer.radius + tolerance
}

fn circular_outer_and_holes(
    circles: &[CircularHole],
    tolerance: f64,
) -> Option<(CircularHole, Vec<CircularHole>)> {
    let mut outer_index = None;
    for (index, outer) in circles.iter().enumerate() {
        if circles.iter().enumerate().all(|(inner_index, inner)| {
            index == inner_index || circle_inside_circle(*outer, *inner, tolerance)
        }) && outer_index.replace(index).is_some()
        {
            return None;
        }
    }
    let outer_index = outer_index?;
    let mut holes = Vec::new();
    for (index, hole) in circles.iter().enumerate() {
        if index != outer_index {
            holes.push(*hole);
        }
    }
    if holes.iter().enumerate().any(|(index, left)| {
        index
            .checked_add(1)
            .and_then(|next| holes.get(next..))
            .is_some_and(|rest| {
                rest.iter().any(|right| {
                    point_distance(left.center, right.center)
                        < left.radius + right.radius - tolerance
                })
            })
    }) {
        return None;
    }
    Some((circles[outer_index], holes))
}

fn chordal_hole_constraint(
    hole: CircularHole,
    points: &[Point2],
    tolerance: f64,
) -> Option<(CircularHole, CircularHole)> {
    let mut minimum = None::<f64>;
    for point in points {
        let distance = point_distance(*point, hole.center);
        minimum = Some(minimum.map_or(distance, |current| current.min(distance)));
    }
    let minimum = minimum?;

    let mut boundary_angles = Vec::new();
    for point in points {
        let distance = point_distance(*point, hole.center);
        if (distance - hole.radius).abs() <= tolerance {
            boundary_angles.push((point.v - hole.center.v).atan2(point.u - hole.center.u));
        }
    }
    boundary_angles.sort_by(f64::total_cmp);
    boundary_angles.dedup_by(|left, right| (*left - *right).abs() <= tolerance / hole.radius);
    let sagitta = match boundary_angles.as_slice() {
        [first, .., last] if boundary_angles.len() >= 3 => boundary_angles
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .chain(std::iter::once(first + std::f64::consts::TAU - last))
            .reduce(f64::max)
            .filter(|gap| *gap <= std::f64::consts::PI)
            .map(|gap| hole.radius * (1.0 - (gap / 2.0).cos())),
        _ => None,
    };
    let sagitta = if minimum >= hole.radius - tolerance {
        sagitta.unwrap_or(0.0)
    } else {
        sagitta.filter(|sagitta| hole.radius - minimum <= sagitta + tolerance)?
    };
    Some((
        CircularHole {
            radius: hole.radius - sagitta,
            ..hole
        },
        hole,
    ))
}

fn triangle_crosses_hole(
    triangle: [Point2; 3],
    exclusion: CircularHole,
    boundary: CircularHole,
    tolerance: f64,
) -> bool {
    if convex_polygon_contains(&triangle, exclusion.center, tolerance) {
        return true;
    }
    (0..3).any(|index| {
        let start = triangle[index];
        let next_index = index.checked_add(1).filter(|&next| next < 3).unwrap_or(0);
        let end = triangle[next_index];
        let near = match [exclusion.center, start, end].map(FinitePoint2::new) {
            [Some(point), Some(start), Some(end)] => {
                point_segment_distance(point, start, end) < exclusion.radius - tolerance
            }
            _ => false,
        };
        near && ![start, end].iter().all(|point| {
            (point_distance(*point, boundary.center) - boundary.radius).abs() <= tolerance
        })
    })
}

fn circle_overlaps_polygon(circle: CircularHole, polygon: &[Point2], tolerance: f64) -> bool {
    polygon_strictly_contains(polygon, circle.center, tolerance)
        || polygon
            .iter()
            .any(|point| point_distance(*point, circle.center) < circle.radius + tolerance)
        || polygon_edge_distances(polygon, circle.center)
            .any(|distance| distance.is_some_and(|distance| distance < circle.radius + tolerance))
}

#[derive(Debug, Clone, Copy)]
struct SurfaceMeasure {
    residual: f64,
    normal: Option<Vector3>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceMeasureMode {
    ResidualOnly,
    WithNormal,
}

fn surface_measure_with(
    ctx: &DecodeContext<'_>,
    surface: &SolvedSurfaceGeometry,
    point: Point3,
    fit_tolerance: Option<f64>,
    mode: SurfaceMeasureMode,
) -> Result<Option<SurfaceMeasure>, cadmpeg_core::CodecError> {
    let with_normal = mode == SurfaceMeasureMode::WithNormal;
    if let SolvedSurfaceGeometry::Nurbs(nurbs) = surface {
        let Some(tolerance) = fit_tolerance else {
            return Ok(None);
        };
        let Some(parameters) =
            evaluate::nurbs_surface_parameter_near_point(ctx, nurbs, point, None)?
        else {
            return Ok(None);
        };
        let Some(partials) =
            evaluate::nurbs_surface_partials(ctx, nurbs, parameters.u, parameters.v)?
        else {
            return Ok(None);
        };
        let residual = point.distance(partials.point.get());
        if residual > tolerance {
            return Ok(None);
        }
        return Ok(Some(SurfaceMeasure {
            residual,
            normal: with_normal
                .then(|| partials.du.cross(partials.dv.get()).unit())
                .flatten(),
        })
        .filter(|measure| measure.residual.is_finite()));
    }
    if let SolvedSurfaceGeometry::Transformed(placed) = surface {
        let _depth = ctx.enter_nested("measure SLDPRT placed surface")?;
        let transform = placed.transform();
        if transform.is_proper_rigid() {
            let Some(inverse) = transform.try_inverse_affine().ok() else {
                return Ok(None);
            };
            let Some(local_point) = inverse.apply_point(point) else {
                return Ok(None);
            };
            let Some(mut measure) =
                surface_measure_with(ctx, placed.basis(), local_point.get(), fit_tolerance, mode)?
            else {
                return Ok(None);
            };
            measure.normal = measure
                .normal
                .and_then(|normal| transform.apply_vector(normal)?.unit());
            return Ok(Some(measure));
        }
    }
    let Some(distance) = surface.signed_distance(point) else {
        return Ok(None);
    };
    Ok(Some(SurfaceMeasure {
        residual: distance.abs(),
        normal: with_normal
            .then(|| surface.normal_at(point))
            .flatten()
            .map(|normal| *normal.as_raw()),
    }))
}

#[cfg(test)]
mod tests;
