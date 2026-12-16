//! Compact reference plane record index.

use crate::layout::compact_component_plane_second_rotation as second_rotation;
use crate::layout::compact_component_plane_second_translation as second_translation;
use crate::layout::compact_offset_front_plane_component as offset_front;
use crate::layout::compact_principal_plane_component as principal_component;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};

const EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_REFERENCE_PLANE_RECORD_E9: f64 = 1e-9;
const EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_PLANE_FRAME_E9: f64 = 1e-9;

/// Millimetres per metre: the component records store metres.
const NATIVE_TO_IR: f64 = 1000.0;

const COMPACT_REFERENCE_PLANE_CLASS: &[u8] = b"moCompRefPlane_c";
const COMPACT_REFERENCE_PLANE_RECORD_LEN: usize = 67;
const COMPACT_COMPONENT_PLANE_RECORD_LEN: usize = 138;

type PlaneFrame = (Point3, Vector3, Vector3);

/// A component frame record: the end of the record and the sketch frame it
/// stores.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ComponentFrame {
    end: usize,
    frame: PlaneFrame,
}

pub(crate) struct CompactReferencePlaneIndex {
    payload_len: usize,
    /// The end of the lane's first `moCompRefPlane_c` class name.
    class_end: Option<usize>,
    declared: Vec<(usize, u32)>,
    components: Vec<(usize, u32)>,
    component_frames: Vec<(usize, ComponentFrame)>,
    principal_components: Vec<(usize, crate::classification::PrincipalPlane)>,
}

/// Where a profile's plane reference source came from (`profile_source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceRoute {
    /// A record inside the profile object.
    Profile,
    /// A record spanning the immediately preceding object through the profile.
    Context,
    /// The lane default.
    Lane,
}

impl CompactReferencePlaneIndex {
    pub(crate) fn new(payload: &[u8]) -> Self {
        let class_end = memchr::memmem::find(payload, COMPACT_REFERENCE_PLANE_CLASS)
            .map(|offset| offset + COMPACT_REFERENCE_PLANE_CLASS.len());
        let mut declared = Vec::new();
        let mut component_frames = Vec::new();
        for offset in memchr::memchr_iter(0x3f, payload) {
            if let Some(start) = offset.checked_sub(46) {
                if let Some(bytes) = payload.get(start..start + COMPACT_REFERENCE_PLANE_RECORD_LEN)
                {
                    if let Some(source) = compact_declared_reference_plane_record(bytes) {
                        declared.push((start, source));
                    }
                }
                if let Some(frame) = payload
                    .get(start..start + offset_front::LEN)
                    .and_then(compact_offset_front_plane_record)
                {
                    component_frames.push((
                        start,
                        ComponentFrame {
                            end: start + offset_front::LEN,
                            frame,
                        },
                    ));
                }
            }
        }
        let mut components = Vec::new();
        let mut principal_components = Vec::new();
        // The trailer count word (2 to 4) and the sentinel of a 138-byte record.
        let sentinel: &[u8] = &[0, 0, 0, 0xff, 0xff, 0xff, 0xff];
        for sentinel_offset in memchr::memmem::find_iter(payload, sentinel) {
            let Some(offset) = sentinel_offset.checked_sub(1) else {
                continue;
            };
            if !matches!(payload[offset], 2..=4) {
                continue;
            }
            if let Some(start) = offset.checked_sub(122) {
                if let Some(bytes) = payload.get(start..start + COMPACT_COMPONENT_PLANE_RECORD_LEN)
                {
                    if let Some(plane) = compact_principal_reference_plane_record(bytes) {
                        principal_components.push((start, plane));
                    }
                    if let Some(source) = compact_component_reference_plane_record(bytes) {
                        components.push((start, source));
                    }
                    if let Some(frame) = compact_component_plane_frame_record(bytes) {
                        component_frames.push((
                            start,
                            ComponentFrame {
                                end: start + COMPACT_COMPONENT_PLANE_RECORD_LEN,
                                frame,
                            },
                        ));
                    }
                }
            }
            if let Some(record) = compact_second_frame_record(payload, offset) {
                component_frames.push(record);
            }
        }
        component_frames.sort_by_key(|(start, _)| *start);
        Self {
            payload_len: payload.len(),
            class_end,
            declared,
            components,
            component_frames,
            principal_components,
        }
    }

    /// The principal plane that every principal-plane component record of
    /// `[start, end)` names, when the interval holds at least one and no custom
    /// component frame (`sldprt.md` §2).
    pub(super) fn principal_profile_plane(
        &self,
        start: usize,
        end: usize,
    ) -> Option<crate::classification::PrincipalPlane> {
        if self.component_frames_in(start, end).next().is_some() {
            return None;
        }
        unique_indexed_value(records_in_range(
            &self.principal_components,
            start,
            end,
            COMPACT_COMPONENT_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        ))
    }

    pub(super) fn has_component_frame(&self, start: usize, end: usize) -> bool {
        self.component_frames_in(start, end).next().is_some()
    }

    /// The component frame records that lie wholly in `[start, end)`.
    fn component_frames_in(
        &self,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = &ComponentFrame> + '_ {
        let first = self
            .component_frames
            .partition_point(|(offset, _)| *offset < start);
        self.component_frames[first..]
            .iter()
            .take_while(move |(offset, _)| *offset < end)
            .map(|(_, record)| record)
            .filter(move |record| record.end <= end)
    }

    pub(super) fn preserved_principal_fallback(
        &self,
        start: usize,
        end: usize,
    ) -> Option<PlaneFrame> {
        let records = records_in_range(
            &self.principal_components,
            start,
            end,
            COMPACT_COMPONENT_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        );
        (!records.is_empty()).then(front_lane_fallback_frame)
    }

    /// The declared records of `[start, end)` that follow the lane's class
    /// name. A lane that writes the class name writes it once, ahead of its
    /// records of the class, so a record need not hold the name in its own
    /// object (`sldprt.md` §2). A lane without the name yields none (DI-73).
    fn declared_in(&self, start: usize, end: usize) -> &[(usize, u32)] {
        let Some(class_end) = self.class_end else {
            return &self.declared[..0];
        };
        records_in_range(
            &self.declared,
            start.max(class_end),
            end,
            COMPACT_REFERENCE_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        )
    }

    fn declared_source(&self, start: usize, end: usize) -> Option<u32> {
        unique_indexed_value(self.declared_in(start, end))
    }

    /// Whether `[start, end)` holds a plane record of any form read here: a
    /// declared record, a component reference or frame, or a principal-plane
    /// component record.
    pub(super) fn holds_plane_record(&self, start: usize, end: usize) -> bool {
        let width = COMPACT_COMPONENT_PLANE_RECORD_LEN;
        !self.declared_in(start, end).is_empty()
            || !records_in_range(&self.components, start, end, width, |(offset, _)| *offset)
                .is_empty()
            || self.component_frames_in(start, end).next().is_some()
            || !records_in_range(
                &self.principal_components,
                start,
                end,
                width,
                |(offset, _)| *offset,
            )
            .is_empty()
    }

    pub(super) fn reference_source(&self, start: usize, end: usize) -> Option<u32> {
        if start > end || end > self.payload_len {
            return None;
        }
        let declared = self.declared_source(start, end);
        let components = records_in_range(
            &self.components,
            start,
            end,
            COMPACT_COMPONENT_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        );
        let mut unique = declared;
        for (_, source) in components {
            match unique {
                Some(first) if first != *source => return None,
                None => unique = Some(*source),
                Some(_) => {}
            }
        }
        unique
    }

    fn lane_source(&self) -> Option<u32> {
        self.declared_source(0, self.payload_len)
            .or_else(|| self.reference_source(0, self.payload_len))
    }

    /// Return the reference plane source for a profile.
    pub(super) fn profile_source(
        &self,
        context_start: usize,
        profile_start: usize,
        profile_end: usize,
    ) -> Option<u32> {
        self.profile_source_route(context_start, profile_start, profile_end)
            .map(|(source, _)| source)
    }

    /// The reference plane source for a profile and the interval it came from.
    pub(super) fn profile_source_route(
        &self,
        context_start: usize,
        profile_start: usize,
        profile_end: usize,
    ) -> Option<(u32, SourceRoute)> {
        if let Some(source) = self.reference_source(profile_start, profile_end) {
            return Some((source, SourceRoute::Profile));
        }
        if let Some(source) = self.reference_source(context_start, profile_end) {
            return Some((source, SourceRoute::Context));
        }
        self.lane_source().map(|source| (source, SourceRoute::Lane))
    }

    pub(crate) fn profile_declared_source(
        &self,
        context_start: usize,
        profile_start: usize,
        profile_end: usize,
    ) -> Option<u32> {
        let source_in = |start| unique_indexed_value(self.declared_in(start, profile_end));
        source_in(profile_start).or_else(|| source_in(context_start))
    }

    /// The model-space sketch frame that the component frame records of a
    /// profile store. Component frames use the profile interval before its
    /// enclosing context.
    pub(super) fn profile_component_frame(
        &self,
        context_start: usize,
        profile_start: usize,
        profile_end: usize,
    ) -> Option<PlaneFrame> {
        if profile_start > profile_end || profile_end > self.payload_len {
            return None;
        }
        let unique = |start| {
            let mut records = self.component_frames_in(start, profile_end);
            let first = records.next()?;
            records
                .all(|record| record.frame == first.frame)
                .then_some(first.frame)
        };
        let frame = unique(profile_start);
        if frame.is_some() || context_start > profile_end {
            return frame;
        }
        unique(context_start)
    }
}

/// Index entries are in byte order. Both ends include only complete records.
fn records_in_range<T>(
    records: &[T],
    start: usize,
    end: usize,
    width: usize,
    offset: impl Fn(&T) -> usize,
) -> &[T] {
    let Some(last) = end.checked_sub(width).filter(|last| start <= *last) else {
        return &records[..0];
    };
    if records.is_empty() {
        return records;
    }
    let first = records.partition_point(|record| offset(record) < start);
    let stop = records.partition_point(|record| offset(record) <= last);
    &records[first..stop]
}

fn unique_indexed_value<T: Copy + PartialEq>(records: &[(usize, T)]) -> Option<T> {
    let (_, first) = records.first()?;
    for (_, candidate) in &records[1..] {
        if candidate != first {
            return None;
        }
    }
    Some(*first)
}

fn compact_principal_reference_plane_record(
    bytes: &[u8],
) -> Option<crate::classification::PrincipalPlane> {
    let source = View::u32_le_at(bytes, principal_component::SOURCE)?;
    let selector = View::u32_le_at(bytes, principal_component::SELECTOR)?;
    if source == 0
        || !matches!(selector, 1 | 2)
        || bytes.get(principal_component::RESERVED..principal_component::SELECTOR) != Some(&[0; 2])
        || bytes.get(principal_component::MATRIX_PRESENT) != Some(&1)
        || bytes.get(principal_component::TRAILER_RESERVED..principal_component::TRAILER_KIND)
            != Some(&[0; 3])
        || !matches!(
            View::u32_le_at(bytes, principal_component::TRAILER_KIND),
            Some(2..=4)
        )
        || View::u32_le_at(bytes, principal_component::TRAILER_SENTINEL) != Some(u32::MAX)
    {
        return None;
    }
    // The selector names the plane. The nonzero u32 at +0 is the plane's
    // feature number, which differs between parts, or the time stamp of the
    // padded form (`sldprt.md` §2).
    let plane = if selector == 2 {
        crate::classification::PrincipalPlane::Top
    } else {
        crate::classification::PrincipalPlane::Right
    };
    let (origin, normal, u_axis) = principal_sketch_frame(plane);
    let v_axis = normal.cross(u_axis);
    [
        u_axis.x, v_axis.x, normal.x, u_axis.y, v_axis.y, normal.y, u_axis.z, v_axis.z, normal.z,
        origin.x, origin.y, origin.z, 1.0,
    ]
    .into_iter()
    .enumerate()
    .all(|(index, expected)| {
        View::f64_le_at(bytes, principal_component::BASIS + index * 8)
            .is_some_and(|value| value == expected)
    })
    .then_some(plane)
}

fn compact_component_reference_plane_record(bytes: &[u8]) -> Option<u32> {
    let source = View::u32_le_at(bytes, 0)?;
    if source == 0
        || bytes.get(8..14)?.iter().any(|byte| *byte != 0)
        || bytes.get(14) != Some(&1)
        || bytes.get(122..126) != Some(&4u32.to_le_bytes())
        || bytes.get(126..130) != Some(&[0xff; 4])
    {
        return None;
    }
    let scalar = |offset| {
        let value = View::f64_le_at(bytes, offset)?;
        value.is_finite().then_some(value)
    };
    let basis = [
        Vector3::new(scalar(15)?, scalar(23)?, scalar(31)?),
        Vector3::new(scalar(39)?, scalar(47)?, scalar(55)?),
        Vector3::new(scalar(63)?, scalar(71)?, scalar(79)?),
    ];
    (basis.iter().all(|vector| {
        (vector.norm() - 1.0).abs()
            <= EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_REFERENCE_PLANE_RECORD_E9
    }) && basis[0].dot(basis[1]).abs()
        <= EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_REFERENCE_PLANE_RECORD_E9
        && basis[0].dot(basis[2]).abs()
            <= EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_REFERENCE_PLANE_RECORD_E9
        && basis[1].dot(basis[2]).abs()
            <= EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_REFERENCE_PLANE_RECORD_E9)
        .then_some(source)
}

fn compact_declared_reference_plane_record(bytes: &[u8]) -> Option<u32> {
    let identity = View::u32_le_at(bytes, 0)?;
    let legacy_source = View::u16_le_at(bytes, 10)?;
    let trailer = bytes.get(47..63)?;
    let common = bytes.get(12..39)?.iter().all(|byte| *byte == 0)
        && bytes.get(39..47) == Some(&1.0f64.to_le_bytes())
        && trailer[..3] == [0; 3]
        && matches!(trailer[3], 2..=4)
        && trailer[4..7] == [0; 3]
        && matches!(trailer[7], 0xf9 | 0xfb | 0xff)
        && trailer[8..11] == [0xff; 3]
        && trailer[11..15] == [0; 4]
        && trailer[15] >= 0x65;
    if !common {
        return None;
    }
    if identity != 0
        && !(bytes.get(4..10)?.iter().all(|byte| *byte == 0) && legacy_source != 0)
        && bytes.get(8..12) == Some(&[0, 0, 3, 0])
    {
        Some(identity)
    } else if identity != 0
        && identity != u32::MAX
        && legacy_source != 0
        && bytes.get(4..10)?.iter().all(|byte| *byte == 0)
    {
        Some(u32::from(legacy_source))
    } else {
        None
    }
}

#[cfg(test)]
fn compact_reference_plane_source(payload: &[u8]) -> Option<u32> {
    CompactReferencePlaneIndex::new(payload).reference_source(0, payload.len())
}

/// The sketch frame of a single-frame component frame record
/// (`compact_principal_plane_component` with selector `0`, `sldprt.md` §2).
fn compact_component_plane_frame_record(bytes: &[u8]) -> Option<PlaneFrame> {
    if bytes.get(principal_component::TRAILER_RESERVED..principal_component::TRAILER_KIND)
        != Some(&[0; 3])
        || View::u32_le_at(bytes, principal_component::TRAILER_KIND) != Some(4)
        || View::u32_le_at(bytes, principal_component::TRAILER_SENTINEL) != Some(u32::MAX)
    {
        return None;
    }
    component_first_frame(bytes)
}

/// The record of a component frame followed by a second frame whose trailer
/// kind word lies at `kind_offset`, with its start (`sldprt.md` §2): the
/// first frame is the sketch frame.
fn compact_second_frame_record(
    payload: &[u8],
    kind_offset: usize,
) -> Option<(usize, ComponentFrame)> {
    let translation = || {
        let start = kind_offset.checked_sub(second_translation::TRAILER_KIND)?;
        let bytes = payload.get(start..start + second_translation::LEN)?;
        let zero_translation = (0..3).all(|index| {
            View::f64_le_at(bytes, second_translation::SECOND_TRANSLATION + index * 8) == Some(0.0)
        });
        (bytes.get(second_translation::SECOND_FLAG) == Some(&0)
            && zero_translation
            && View::f64_le_at(bytes, second_translation::SECOND_SCALE) == Some(1.0)
            && bytes.get(second_translation::TRAILER_RESERVED) == Some(&0)
            && View::u32_le_at(bytes, second_translation::TRAILER_KIND) == Some(4)
            && View::u32_le_at(bytes, second_translation::TRAILER_SENTINEL) == Some(u32::MAX))
        .then_some((start, bytes))
    };
    let rotation = || {
        let start = kind_offset.checked_sub(second_rotation::TRAILER_KIND)?;
        let bytes = payload.get(start..start + second_rotation::LEN)?;
        let zero_translation = (0..3).all(|index| {
            View::f64_le_at(bytes, second_rotation::SECOND_TRANSLATION + index * 8) == Some(0.0)
        });
        if bytes.get(second_rotation::SECOND_FLAG) != Some(&1)
            || !zero_translation
            || View::f64_le_at(bytes, second_rotation::SECOND_SCALE) != Some(1.0)
            || bytes.get(second_rotation::TRAILER_RESERVED) != Some(&0)
            || View::u32_le_at(bytes, second_rotation::TRAILER_KIND) != Some(4)
            || View::u32_le_at(bytes, second_rotation::TRAILER_SENTINEL) != Some(u32::MAX)
        {
            return None;
        }
        axes_frame(read_matrix(bytes, second_rotation::SECOND_BASIS)?, [0.0; 3])?;
        Some((start, bytes))
    };
    let (start, bytes) = translation().or_else(rotation)?;
    if bytes.get(second_translation::SECOND_MARKER..second_translation::SECOND_FLAG)
        != Some(&[0, 1, 0])
    {
        return None;
    }
    let frame = component_first_frame(bytes)?;
    Some((
        start,
        ComponentFrame {
            end: start + bytes.len(),
            frame,
        },
    ))
}

/// The model-space sketch frame of the first frame of a component frame
/// record: selector `0`, matrix-present byte `1`, a row-major orthonormal
/// right-handed matrix `M` whose columns are the u-axis, v-axis and normal, a
/// translation `t` and the scale `1`. The origin is `-M * t`.
fn component_first_frame(bytes: &[u8]) -> Option<PlaneFrame> {
    if bytes.get(principal_component::RESERVED..principal_component::MATRIX_PRESENT)
        != Some(&[0; 6])
        || bytes.get(principal_component::MATRIX_PRESENT) != Some(&1)
        || View::f64_le_at(bytes, principal_component::SCALE) != Some(1.0)
    {
        return None;
    }
    let matrix = read_matrix(bytes, principal_component::BASIS)?;
    let translation = read_vector(bytes, principal_component::TRANSLATION)?;
    axes_frame(matrix, translation)
}

fn read_matrix(bytes: &[u8], offset: usize) -> Option<[f64; 9]> {
    let mut matrix = [0.0; 9];
    for (index, value) in matrix.iter_mut().enumerate() {
        *value = View::f64_le_at(bytes, offset + index * 8).filter(|value| value.is_finite())?;
    }
    Some(matrix)
}

fn read_vector(bytes: &[u8], offset: usize) -> Option<[f64; 3]> {
    let mut vector = [0.0; 3];
    for (index, value) in vector.iter_mut().enumerate() {
        *value = View::f64_le_at(bytes, offset + index * 8).filter(|value| value.is_finite())?;
    }
    Some(vector)
}

/// The `(origin, normal, u-axis)` frame, in millimetres, of the row-major
/// matrix `matrix` whose columns are the u-axis, v-axis and normal, and of the
/// translation `translation` in metres, for which the origin is
/// `-matrix * translation`.
fn axes_frame(matrix: [f64; 9], translation: [f64; 3]) -> Option<PlaneFrame> {
    let u_axis = Vector3::new(matrix[0], matrix[3], matrix[6]);
    let v_axis = Vector3::new(matrix[1], matrix[4], matrix[7]);
    let normal = Vector3::new(matrix[2], matrix[5], matrix[8]);
    let expected_normal = u_axis.cross(v_axis);
    let tolerance = EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_PLANE_FRAME_E9;
    if [u_axis, v_axis, normal]
        .iter()
        .any(|axis| (axis.dot(*axis) - 1.0).abs() > tolerance)
        || u_axis.dot(v_axis).abs() > tolerance
        || (expected_normal.x - normal.x).abs() > tolerance
        || (expected_normal.y - normal.y).abs() > tolerance
        || (expected_normal.z - normal.z).abs() > tolerance
    {
        return None;
    }
    let [x, y, z] = translation;
    let origin = |axis: usize| {
        -(matrix[axis * 3] * x + matrix[axis * 3 + 1] * y + matrix[axis * 3 + 2] * z) * NATIVE_TO_IR
    };
    Some((Point3::new(origin(0), origin(1), origin(2)), normal, u_axis))
}

/// The sketch frame of a matrix-free component record
/// (`compact_offset_front_plane_component`, `sldprt.md` §2): the Front axes
/// with the origin `-t` for its translation `t`.
fn compact_offset_front_plane_record(bytes: &[u8]) -> Option<PlaneFrame> {
    if View::u32_le_at(bytes, offset_front::SOURCE)? == 0
        || bytes.get(offset_front::RESERVED..offset_front::TRANSLATION) != Some(&[0; 7])
        || View::f64_le_at(bytes, offset_front::SCALE) != Some(1.0)
    {
        return None;
    }
    let sentinel = bytes.get(offset_front::TRAILER_SENTINEL..offset_front::TRAILER_ZERO)?;
    let translation = read_vector(bytes, offset_front::TRANSLATION)?;
    if translation == [0.0; 3]
        || bytes.get(offset_front::TRAILER_RESERVED..offset_front::TRAILER_KIND) != Some(&[0; 3])
        || !matches!(
            View::u32_le_at(bytes, offset_front::TRAILER_KIND),
            Some(2..=4)
        )
        || !matches!(sentinel[0], 0xf9 | 0xfb | 0xff)
        || sentinel[1..] != [0xff; 3]
        || bytes.get(offset_front::TRAILER_ZERO..offset_front::OBJECT_KIND) != Some(&[0; 4])
        || bytes
            .get(offset_front::OBJECT_KIND)
            .is_none_or(|kind| *kind < 0x65)
    {
        return None;
    }
    axes_frame([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], translation)
}

/// The frame the decoder keeps for a Front reference whose profile holds
/// principal-plane component records that `principal_profile_frame` does not
/// bind, and for a sketch block definition whose own object holds such
/// records (`sldprt-open-items.md` SF-01). No support plane stores it.
fn front_lane_fallback_frame() -> PlaneFrame {
    (
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
    )
}

/// The model-space `(origin, normal, u-axis)` frame of a principal plane
/// (`sldprt.md` §2): the Top frame is the frame its principal-plane component
/// record stores.
pub(crate) fn principal_sketch_frame(
    plane: crate::classification::PrincipalPlane,
) -> (Point3, Vector3, Vector3) {
    use crate::classification::PrincipalPlane;
    match plane {
        PrincipalPlane::Front => (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        PrincipalPlane::Top => (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        PrincipalPlane::Right => (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        ),
    }
}

/// How a profile sketch's support frame was chosen (open items DI-73 and
/// SF-01).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaneBinding {
    /// A record of the profile's own object, or a stored plane frame, gives
    /// the frame.
    Stored,
    /// A principal-plane component record of the profile's own object names
    /// the plane (`sldprt.md` §2).
    Principal(crate::classification::PrincipalPlane),
    /// The frame is the principal Top plane that the profile's feature-input
    /// plane reference names.
    TopReference,
    /// The frame is the plane that the reference of the preceding object or
    /// the lane's default reference names. `own_records` is whether the
    /// profile's own object holds plane records, which then give no single
    /// plane.
    Borrowed { own_records: bool },
    /// A legacy configuration sketch with no frame of its own takes the only
    /// frame of the other sketches of its lane.
    LaneFrame,
    /// The Front lane fallback frame (SF-01): a Front reference whose
    /// profile's principal-plane component records `principal_profile_frame`
    /// does not bind, or that a sketch block definition holds.
    FrontFallback,
}

impl PlaneBinding {
    /// The principal plane whose own component record gave the frame.
    pub(crate) fn principal(self) -> Option<crate::classification::PrincipalPlane> {
        match self {
            Self::Principal(plane) => Some(plane),
            _ => None,
        }
    }
}

/// The binding route of each profile sketch whose route is not
/// [`PlaneBinding::Stored`], recorded where its frame was chosen.
#[derive(Debug, Default)]
pub(crate) struct PlaneBindings(
    std::collections::HashMap<cadmpeg_ir::design::ids::SketchId, PlaneBinding>,
);

/// Named sketches grouped by the principal plane they lie on.
#[derive(Default)]
struct PlaneGroups(Vec<(&'static str, crate::loss::NamedCount)>);

impl PlaneGroups {
    fn push(&mut self, placement: PlaneFrame, name: &str) {
        let plane = [
            (
                crate::classification::PrincipalPlane::Front,
                "the Front plane",
            ),
            (crate::classification::PrincipalPlane::Top, "the Top plane"),
            (
                crate::classification::PrincipalPlane::Right,
                "the Right plane",
            ),
        ]
        .into_iter()
        .find(|(plane, _)| principal_sketch_frame(*plane) == placement)
        .map_or("another plane", |(_, label)| label);
        if let Some((_, named)) = self.0.iter_mut().find(|(label, _)| *label == plane) {
            named.push(name);
        } else {
            let mut named = crate::loss::NamedCount::default();
            named.push(name);
            self.0.push((plane, named));
        }
    }

    fn count(&self) -> usize {
        self.0.iter().map(|(_, named)| named.count()).sum()
    }
}

impl std::fmt::Display for PlaneGroups {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, (plane, named)) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{} on {plane} ({named})", named.count())?;
        }
        Ok(())
    }
}

impl PlaneBindings {
    pub(super) fn record(
        &mut self,
        sketch: &cadmpeg_ir::design::ids::SketchId,
        binding: PlaneBinding,
    ) {
        if binding == PlaneBinding::Stored {
            self.0.remove(sketch);
        } else {
            self.0.insert(sketch.clone(), binding);
        }
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// The principal plane that the component record of `sketch`'s own profile
    /// names.
    pub(crate) fn principal(
        &self,
        sketch: &cadmpeg_ir::design::ids::SketchId,
    ) -> Option<crate::classification::PrincipalPlane> {
        self.0.get(sketch)?.principal()
    }

    /// The loss naming the recorded sketches by the route that gave each its
    /// plane. Which plane these sketches lie on is open item DI-73.
    pub(crate) fn note(
        &self,
        sketches: &[crate::design_read::sketches::Sketch],
    ) -> Option<cadmpeg_ir::report::loss::LossNote> {
        let top = principal_sketch_frame(crate::classification::PrincipalPlane::Top);
        let mut top_reference = crate::loss::NamedCount::default();
        let mut borrowed = PlaneGroups::default();
        let mut borrowed_over_own = PlaneGroups::default();
        let mut lane_frame = PlaneGroups::default();
        let mut front_fallback = crate::loss::NamedCount::default();
        for sketch in sketches {
            let Some(placement) = sketch
                .resolved_placement()
                .map(|(origin, normal, u_axis)| (origin.get(), normal.get(), u_axis.get()))
            else {
                continue;
            };
            let name = sketch.name.as_deref().unwrap_or(sketch.id.as_str());
            match self.0.get(&sketch.id) {
                Some(PlaneBinding::TopReference) if placement == top => top_reference.push(name),
                Some(PlaneBinding::Borrowed { own_records: false }) => {
                    borrowed.push(placement, name);
                }
                Some(PlaneBinding::Borrowed { own_records: true }) => {
                    borrowed_over_own.push(placement, name);
                }
                Some(PlaneBinding::LaneFrame) => lane_frame.push(placement, name),
                Some(PlaneBinding::FrontFallback) => front_fallback.push(name),
                _ => {}
            }
        }
        let mut routes = Vec::new();
        if borrowed.count() > 0 {
            routes.push(format!(
                "{} take the plane that the plane reference of the preceding feature object or \
                 the lane's default reference names, and neither their own object nor a plane \
                 object that the plane pointer of their sketch names holds a plane record the \
                 decoder reads ({borrowed})",
                borrowed.count(),
            ));
        }
        if borrowed_over_own.count() > 0 {
            routes.push(format!(
                "{} take the plane that the plane reference of the preceding feature object or \
                 the lane's default reference names, because the plane records of their own \
                 object give no single plane and no plane object that the plane pointer of \
                 their sketch names gives one ({borrowed_over_own})",
                borrowed_over_own.count(),
            ));
        }
        if !top_reference.is_empty() {
            routes.push(format!(
                "{} lie on the Top plane (origin 0,0,0, normal +Y, u-axis +X) that their \
                 feature-input plane reference names, and the B-rep of some sketches bound this \
                 way lies on another principal plane ({top_reference})",
                top_reference.count(),
            ));
        }
        if lane_frame.count() > 0 {
            routes.push(format!(
                "{} are legacy configuration sketches with no frame of their own that take the \
                 only frame of the other sketches of their configuration lane ({lane_frame})",
                lane_frame.count(),
            ));
        }
        if !front_fallback.is_empty() {
            routes.push(format!(
                "{} lie on the Front lane fallback frame (origin 0,0,0, normal -Y, u-axis -Z), \
                 which no plane of the part stores, because their reference names the Front \
                 plane, their own object holds principal-plane component records, and the \
                 decoder binds them to no plane by those records (sldprt.md §2): the records \
                 name two planes, a component frame record lies from the preceding object \
                 through the profile, their own object holds a plane reference other than a \
                 declared Front record, or the sketch is a sketch block definition, whose \
                 frame the decoder takes from its plane reference, open item SF-01 \
                 ({front_fallback})",
                front_fallback.count(),
            ));
        }
        let total = borrowed.count()
            + borrowed_over_own.count()
            + top_reference.count()
            + lane_frame.count()
            + front_fallback.count();
        (total > 0).then(|| {
            crate::loss::SldprtLossCode::SketchPlaneBindingAssumed.note(format!(
                "{total} profile sketch(es) lie on a plane the decoder assumes \
                 (sldprt-open-items.md DI-73): {}.",
                routes.join("; "),
            ))
        })
    }
}

#[cfg(test)]
mod compact_reference_planes_tests;
