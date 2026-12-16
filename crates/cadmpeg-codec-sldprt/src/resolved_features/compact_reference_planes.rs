//! Compact reference plane record index.

use crate::layout::compact_component_plane_frame as component_frame;
use crate::layout::compact_component_plane_second_rotation as second_rotation;
use crate::layout::compact_component_plane_second_translation as second_translation;
use crate::layout::compact_offset_front_plane_component as offset_front;
use crate::layout::compact_principal_plane_component as principal_component;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};

const EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_PLANE_FRAME_E9: f64 = 1e-9;

/// Millimetres per metre: the component records store metres.
const NATIVE_TO_IR: f64 = 1000.0;

const COMPACT_REFERENCE_PLANE_CLASS: &[u8] = b"moCompRefPlane_c";
const COMPACT_REFERENCE_PLANE_RECORD_LEN: usize = 67;
const COMPACT_COMPONENT_PLANE_RECORD_LEN: usize = 138;

type PlaneFrame = (Point3, Vector3, Vector3);

/// A component frame record: the feature number at +0, zero where it names
/// none, the end of the record, the sketch frame it stores, and whether its
/// second frame turns the first by a half turn about the u-axis or the
/// v-axis, which marks a sketch whose normal points into the face it lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ComponentFrame {
    source: u32,
    end: usize,
    frame: PlaneFrame,
    inward: bool,
}

/// A principal-plane component record: the plane its selector names, the
/// sketch frame its matrix stores on that plane, and the end of the record.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PrincipalRecord {
    plane: crate::classification::PrincipalPlane,
    frame: PlaneFrame,
    end: usize,
}

pub(crate) struct CompactReferencePlaneIndex {
    payload_len: usize,
    /// The end of the lane's first `moCompRefPlane_c` class name.
    class_end: Option<usize>,
    declared: Vec<(usize, u32)>,
    component_frames: Vec<(usize, ComponentFrame)>,
    /// The starts of the records whose first frame reads (`first_frame`),
    /// whatever their trailer, in byte order.
    frame_heads: Vec<usize>,
    principal_components: Vec<(usize, PrincipalRecord)>,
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
                if let Some(source) = compact_declared_reference_plane_record(payload, start) {
                    declared.push((start, source));
                }
                if let Some(record) = component_frame_record(payload, start) {
                    component_frames.push((start, record));
                }
            }
        }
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
            for kind_offset in [
                component_frame::TRAILER_KIND,
                second_translation::TRAILER_KIND,
                second_rotation::TRAILER_KIND,
            ] {
                if let Some(start) = offset.checked_sub(kind_offset) {
                    if let Some(record) = component_frame_record(payload, start) {
                        component_frames.push((start, record));
                    }
                    if let Some(record) = principal_record(payload, start) {
                        principal_components.push((start, record));
                    }
                }
            }
        }
        component_frames.sort_by_key(|(start, _)| *start);
        component_frames.dedup_by_key(|(start, _)| *start);
        principal_components.sort_by_key(|(start, _)| *start);
        principal_components.dedup_by_key(|(start, _)| *start);
        let frame_heads = memchr::memmem::find_iter(payload, &1.0f64.to_le_bytes())
            .filter_map(|scale| scale.checked_sub(component_frame::SCALE))
            .filter(|&start| payload.get(start..).and_then(first_frame).is_some())
            .collect();
        Self {
            payload_len: payload.len(),
            class_end,
            declared,
            component_frames,
            frame_heads,
            principal_components,
        }
    }

    /// The principal plane and the sketch frame that every principal-plane
    /// component record lying wholly in `[start, end)` gives, when the
    /// interval holds at least one and no custom component frame
    /// (`sldprt.md` §2).
    pub(super) fn principal_profile_plane(
        &self,
        start: usize,
        end: usize,
    ) -> Option<(crate::classification::PrincipalPlane, PlaneFrame)> {
        if self.component_frames_in(start, end).next().is_some() {
            return None;
        }
        let mut placements = records_in_range(
            &self.principal_components,
            start,
            end,
            COMPACT_COMPONENT_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        )
        .iter()
        .filter(|(_, record)| record.end <= end)
        .map(|(_, record)| (record.plane, record.frame));
        let first = placements.next()?;
        placements.all(|other| other == first).then_some(first)
    }

    /// Whether `[start, end)` holds a record whose first frame reads but that
    /// no component frame record read here holds: a record of another trailer
    /// or second rotation (`sldprt.md` §2, open item DI-73).
    pub(super) fn holds_unread_frame_record(&self, start: usize, end: usize) -> bool {
        let first = self.frame_heads.partition_point(|head| *head < start);
        self.frame_heads[first..]
            .iter()
            .take_while(|head| **head + component_frame::SCALE + 8 <= end)
            .any(|&head| {
                !self
                    .component_frames
                    .iter()
                    .any(|(record, frame)| *record <= head && head < frame.end)
            })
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
    /// declared record, a component frame record, or a principal-plane
    /// component record.
    pub(super) fn holds_plane_record(&self, start: usize, end: usize) -> bool {
        let width = COMPACT_COMPONENT_PLANE_RECORD_LEN;
        !self.declared_in(start, end).is_empty()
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
        let mut unique = self.declared_source(start, end);
        let sources = self
            .component_frames_in(start, end)
            .map(|record| record.source)
            .filter(|source| *source != 0);
        for source in sources {
            match unique {
                Some(first) if first != source => return None,
                None => unique = Some(source),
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
        self.placing_records([context_start, profile_start, profile_end])
            .map(|(_, frame)| frame)
    }

    /// The start of the interval whose component frame records place a
    /// profile, and the frame they agree on: the profile interval, else its
    /// enclosing context.
    fn placing_records(
        &self,
        [context_start, profile_start, profile_end]: [usize; 3],
    ) -> Option<(usize, PlaneFrame)> {
        if profile_start > profile_end || profile_end > self.payload_len {
            return None;
        }
        let unique = |start| {
            let mut records = self.component_frames_in(start, profile_end);
            let first = records.next()?;
            records
                .all(|record| record.frame == first.frame)
                .then_some((start, first.frame))
        };
        unique(profile_start).or_else(|| {
            (context_start <= profile_end)
                .then(|| unique(context_start))
                .flatten()
        })
    }

    /// Whether the component frame records that place a profile, where they
    /// store `frame`, turn it by a half turn about its u-axis or its v-axis:
    /// the normal of such a sketch points into the face it lies on
    /// (`sldprt.md` §2). Records that disagree give `false`.
    pub(super) fn inward_normal(&self, interval: [usize; 3], frame: PlaneFrame) -> bool {
        let Some((start, placed)) = self.placing_records(interval) else {
            return false;
        };
        let mut records = self.component_frames_in(start, interval[2]);
        placed == frame && records.all(|record| record.inward)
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

/// The principal-plane component record that starts at `start` (`sldprt.md`
/// §2): a nonzero u32 at +0, the selector `2` (Top) or `1` (Right), the
/// matrix-present byte `1`, a row-major orthonormal right-handed matrix whose
/// normal column is the normal of the plane the selector names, a zero
/// translation and the scale `1`, then the trailer or a second frame. The
/// matrix's u-axis and v-axis columns are the sketch's axes: the principal
/// frame's axes, or these axes turned about the normal.
fn principal_record(payload: &[u8], start: usize) -> Option<PrincipalRecord> {
    use crate::classification::PrincipalPlane;
    let bytes = payload.get(start..)?;
    let plane = match View::u32_le_at(bytes, principal_component::SELECTOR)? {
        2 => PrincipalPlane::Top,
        1 => PrincipalPlane::Right,
        _ => return None,
    };
    if View::u32_le_at(bytes, principal_component::SOURCE)? == 0
        || bytes.get(principal_component::RESERVED..principal_component::SELECTOR) != Some(&[0; 2])
        || bytes.get(principal_component::MATRIX_PRESENT) != Some(&1)
        || read_vector(bytes, principal_component::TRANSLATION)? != [0.0; 3]
        || View::f64_le_at(bytes, principal_component::SCALE) != Some(1.0)
    {
        return None;
    }
    let (origin, normal, _) = principal_sketch_frame(plane);
    let (_, stored_normal, u_axis) =
        axes_frame(read_matrix(bytes, principal_component::BASIS)?, [0.0; 3])?;
    if stored_normal != normal {
        return None;
    }
    let len = if bytes.get(second_rotation::SECOND_MARKER..second_rotation::SECOND_FLAG)
        == Some(&[0, 1, 0])
    {
        principal_second_frame_len(bytes)?
    } else {
        let bytes = bytes.get(..principal_component::LEN)?;
        principal_trailer(
            bytes,
            principal_component::TRAILER_RESERVED,
            principal_component::TRAILER_KIND,
            principal_component::TRAILER_SENTINEL,
        )
        .then_some(principal_component::LEN)?
    };
    // A stored `-0.0` component becomes `0.0`, so that the principal matrix
    // gives the principal frame bit for bit.
    let u_axis = Vector3::new(u_axis.x + 0.0, u_axis.y + 0.0, u_axis.z + 0.0);
    Some(PrincipalRecord {
        plane,
        frame: (origin, normal, u_axis),
        end: start + len,
    })
}

/// The length of a principal-plane component record whose first frame is
/// followed by `00 01 00` and the second frame of
/// `compact_component_plane_second_rotation`: the flag byte `1`, a rotation
/// about the normal of the first frame, a zero translation and the scale `1`,
/// then one zero byte and the trailer.
fn principal_second_frame_len(bytes: &[u8]) -> Option<usize> {
    if bytes.get(second_rotation::SECOND_FLAG) != Some(&1) {
        return None;
    }
    let (_, normal, _) = axes_frame(read_matrix(bytes, second_rotation::SECOND_BASIS)?, [0.0; 3])?;
    let bytes = bytes.get(..second_rotation::LEN)?;
    (normal == Vector3::new(0.0, 0.0, 1.0)
        && read_vector(bytes, second_rotation::SECOND_TRANSLATION)? == [0.0; 3]
        && View::f64_le_at(bytes, second_rotation::SECOND_SCALE) == Some(1.0)
        && principal_trailer(
            bytes,
            second_rotation::TRAILER_RESERVED,
            second_rotation::TRAILER_KIND,
            second_rotation::TRAILER_SENTINEL,
        ))
    .then_some(second_rotation::LEN)
}

/// Whether a principal-plane trailer holds zero bytes from `reserved` to
/// `kind`, the trailer-kind word `2`, `3` or `4` at `kind` and the sentinel
/// `0xffffffff` at `sentinel`.
fn principal_trailer(bytes: &[u8], reserved: usize, kind: usize, sentinel: usize) -> bool {
    bytes
        .get(reserved..kind)
        .is_some_and(|zeros| zeros.iter().all(|byte| *byte == 0))
        && matches!(View::u32_le_at(bytes, kind), Some(2..=4))
        && View::u32_le_at(bytes, sentinel) == Some(u32::MAX)
}

/// The feature number of the declared Front record that starts at `start`
/// (`sldprt.md` §2): the u32 at +0, or, in the padded form, whose u32 at +0 is
/// a time stamp and whose u32 at +4 is zero, the u32 before the record.
fn compact_declared_reference_plane_record(payload: &[u8], start: usize) -> Option<u32> {
    let bytes = payload.get(start..start + COMPACT_REFERENCE_PLANE_RECORD_LEN)?;
    let identity = View::u32_le_at(bytes, 0)?;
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
    if !common || identity == 0 || bytes.get(8..12) != Some(&[0, 0, 3, 0]) {
        return None;
    }
    if bytes.get(4..8) != Some(&[0; 4]) {
        return Some(identity);
    }
    if identity == u32::MAX {
        return None;
    }
    View::u32_le_at(payload, start.checked_sub(4)?).filter(|source| *source != 0)
}

#[cfg(test)]
fn compact_reference_plane_source(payload: &[u8]) -> Option<u32> {
    CompactReferencePlaneIndex::new(payload).reference_source(0, payload.len())
}

/// The component frame record that starts at `start` (`sldprt.md` §2): the
/// single-frame form (`compact_component_plane_frame`), a second-frame form
/// (`compact_component_plane_second_translation`,
/// `compact_component_plane_second_rotation`) or the matrix-free form
/// (`compact_offset_front_plane_component`).
fn component_frame_record(payload: &[u8], start: usize) -> Option<ComponentFrame> {
    let bytes = payload.get(start..)?;
    let source = View::u32_le_at(bytes, component_frame::SOURCE)?;
    let (len, frame, inward) = if bytes.get(component_frame::MATRIX_PRESENT)? == &1 {
        matrix_frame_record(bytes)?
    } else {
        (offset_front::LEN, offset_front_frame(bytes)?, false)
    };
    Some(ComponentFrame {
        source,
        end: start + len,
        frame,
        inward,
    })
}

/// The length and sketch frame of a component frame record with a matrix:
/// the reserved fields and the selector zero, a row-major orthonormal
/// right-handed matrix `M` whose columns are the u-axis, v-axis and normal, a
/// translation `t` and the scale `1`, then the trailer or a second frame. The
/// origin is `-M * t`. The flag is whether the second frame is a half turn
/// about the u-axis or the v-axis.
fn matrix_frame_record(bytes: &[u8]) -> Option<(usize, PlaneFrame, bool)> {
    let frame = first_frame(bytes)?;
    let (len, inward) = if bytes
        .get(second_translation::SECOND_MARKER..second_translation::SECOND_FLAG)
        == Some(&[0, 1, 0])
    {
        second_frame_len(bytes)?
    } else {
        let trailer = bytes.get(..component_frame::LEN)?;
        (trailer.get(component_frame::TRAILER_RESERVED..component_frame::TRAILER_KIND)
            == Some(&[0; 3])
            && matches!(
                View::u32_le_at(trailer, component_frame::TRAILER_KIND),
                Some(3 | 4)
            )
            && View::u32_le_at(trailer, component_frame::TRAILER_SENTINEL) == Some(u32::MAX))
        .then_some((component_frame::LEN, false))?
    };
    Some((len, frame, inward))
}

/// The first frame of a component frame record with a matrix, whatever
/// follows it: the reserved fields and the selector zero, the matrix-present
/// byte `1`, a row-major orthonormal right-handed matrix `M` whose columns
/// are the u-axis, v-axis and normal, a translation `t` and the scale `1`.
fn first_frame(bytes: &[u8]) -> Option<PlaneFrame> {
    if bytes.get(component_frame::RESERVED..component_frame::MATRIX_PRESENT) != Some(&[0; 6])
        || bytes.get(component_frame::MATRIX_PRESENT) != Some(&1)
        || View::f64_le_at(bytes, component_frame::SCALE) != Some(1.0)
    {
        return None;
    }
    axes_frame(
        read_matrix(bytes, component_frame::BASIS)?,
        read_vector(bytes, component_frame::TRANSLATION)?,
    )
}

/// The length of a component frame record whose first frame is followed by
/// `00 01 00` and a second frame: flag `0` with no rotation, or flag `1` with
/// a rotation that is the identity or a half turn about one axis of the first
/// frame; then a zero translation, the scale `1` and the trailer, whose kind
/// word is `4` or `3`. The flag is
/// whether the rotation is a half turn about the u-axis or the v-axis: one
/// that negates the normal.
fn second_frame_len(bytes: &[u8]) -> Option<(usize, bool)> {
    let (len, inward, translation, scale, reserved, kind, sentinel) =
        match bytes.get(second_translation::SECOND_FLAG)? {
            0 => (
                second_translation::LEN,
                false,
                second_translation::SECOND_TRANSLATION,
                second_translation::SECOND_SCALE,
                second_translation::TRAILER_RESERVED,
                second_translation::TRAILER_KIND,
                second_translation::TRAILER_SENTINEL,
            ),
            1 => {
                let rotation = read_matrix(bytes, second_rotation::SECOND_BASIS)?;
                if !identity_or_half_turn(rotation) {
                    return None;
                }
                (
                    second_rotation::LEN,
                    rotation[8] < 0.0,
                    second_rotation::SECOND_TRANSLATION,
                    second_rotation::SECOND_SCALE,
                    second_rotation::TRAILER_RESERVED,
                    second_rotation::TRAILER_KIND,
                    second_rotation::TRAILER_SENTINEL,
                )
            }
            _ => return None,
        };
    let bytes = bytes.get(..len)?;
    (read_vector(bytes, translation)? == [0.0; 3]
        && View::f64_le_at(bytes, scale) == Some(1.0)
        && bytes.get(reserved) == Some(&0)
        && matches!(View::u32_le_at(bytes, kind), Some(3 | 4))
        && View::u32_le_at(bytes, sentinel) == Some(u32::MAX))
    .then_some((len, inward))
}

/// Whether the row-major rotation is the identity or a half turn about one
/// axis: a diagonal of `1` and `-1` entries whose product is `1`.
fn identity_or_half_turn(rotation: [f64; 9]) -> bool {
    let diagonal = [rotation[0], rotation[4], rotation[8]];
    [1, 2, 3, 5, 6, 7]
        .into_iter()
        .all(|index| rotation[index] == 0.0)
        && diagonal.iter().all(|value| value.abs() == 1.0)
        && diagonal.iter().product::<f64>() == 1.0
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
fn offset_front_frame(bytes: &[u8]) -> Option<PlaneFrame> {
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
    /// The face frame of a plane-data object of the profile's own object that
    /// is written as a class token after the stop of the archive walk, taken
    /// as a `moFaceRefPlnData_c` object (`sldprt.md` §2).
    FaceClassAssumed,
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
        let mut face_class = PlaneGroups::default();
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
                Some(PlaneBinding::FaceClassAssumed) => face_class.push(placement, name),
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
        if face_class.count() > 0 {
            routes.push(format!(
                "{} take the face frame of a plane-data object of their own object that is \
                 written as a class token after the stop of the archive walk of their lane, or \
                 in a lane that no walk read, whose map index is at or above the map counter \
                 at the stop; the decoder \
                 takes the token for `moFaceRefPlnData_c` (sldprt.md §2) ({face_class})",
                face_class.count(),
            ));
        }
        let total = borrowed.count()
            + borrowed_over_own.count()
            + top_reference.count()
            + lane_frame.count()
            + front_fallback.count()
            + face_class.count();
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
