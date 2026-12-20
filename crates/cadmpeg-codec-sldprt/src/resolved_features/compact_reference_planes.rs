//! Compact reference plane record index.

use super::curves::SketchPlaneFrame;
use crate::classification::PrincipalPlane;
use crate::layout::compact_component_plane_frame as component_frame;
use crate::layout::compact_component_plane_second_rotation as second_rotation;
use crate::layout::compact_component_plane_second_translation as second_translation;
use crate::layout::compact_offset_front_plane_component as offset_front;
use crate::layout::compact_principal_plane_component as principal_component;
use crate::layout::compact_principal_plane_component_second_rotation as principal_second_rotation;
use crate::layout::compact_principal_plane_component_second_translation as principal_second_translation;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const EPS_COMPACT_REFERENCE_PLANES_COMPACT_COMPONENT_PLANE_FRAME_E9: f64 = 1e-9;

/// Millimetres per metre: the component records store metres.
const NATIVE_TO_IR: f64 = 1000.0;

const COMPACT_REFERENCE_PLANE_CLASS: &[u8] = b"moCompRefPlane_c";
const COMPACT_REFERENCE_PLANE_RECORD_LEN: usize = 67;
const COMPACT_COMPONENT_PLANE_RECORD_LEN: usize = 138;

type PlaneFrame = (Point3, Vector3, Vector3);

/// A component frame record: the feature number at +0, zero where it names
/// none, the end of the record, the sketch frame it stores, whether its
/// second frame turns the first by a half turn about the u-axis or the
/// v-axis, which marks a sketch whose normal points into the face it lies on,
/// and whether it is a single-frame record with the trailer-kind word `3`,
/// which places only the profile whose object holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ComponentFrame {
    source: u32,
    end: usize,
    frame: PlaneFrame,
    inward: bool,
    kind_three: bool,
}

/// A principal-plane component record: the plane its selector names, the
/// sketch frame its matrix stores on that plane, the inward mark of its
/// second frame and the end of the record.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PrincipalRecord {
    plane: PrincipalPlane,
    frame: PlaneFrame,
    inward: bool,
    end: usize,
}

/// The placement that the principal-plane component records of a profile
/// give (`sldprt.md` §2, §3.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PrincipalPlacement {
    /// The plane their selector names.
    pub(crate) plane: PrincipalPlane,
    /// The sketch frame on that plane.
    pub(crate) frame: PlaneFrame,
    /// Whether their second frame marks a normal that points into the face.
    pub(crate) inward: bool,
    /// Whether the records turn the plane's axes in different ways, so that
    /// the frame is the plane's principal frame by assumption.
    pub(crate) axes_assumed: bool,
}

/// The plane that a plane reference record names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaneSource {
    /// The plane whose feature number this is.
    Feature(u32),
    /// The principal plane that the selector of a padded declared record
    /// names (`sldprt.md` §2). `before` is the u32 before the record where it
    /// lies in the lane after the class name and can be a feature number.
    Padded {
        plane: PrincipalPlane,
        before: Option<u32>,
    },
}

impl PlaneSource {
    /// The feature number of the plane in `plane_frames`. A padded record
    /// names the one plane of the table that is the principal plane of its
    /// selector, and gives none where the u32 before it is the feature number
    /// of another plane of the table.
    pub(crate) fn feature(self, plane_frames: &HashMap<u32, SketchPlaneFrame>) -> Option<u32> {
        match self {
            Self::Feature(feature) => Some(feature),
            Self::Padded { plane, before } => {
                let mut named = plane_frames
                    .iter()
                    .filter(|(_, frame)| frame.principal == Some(plane))
                    .map(|(feature, _)| *feature);
                let feature = named.next()?;
                if named.next().is_some() {
                    return None;
                }
                let contradicted = before
                    .is_some_and(|before| before != feature && plane_frames.contains_key(&before));
                (!contradicted).then_some(feature)
            }
        }
    }
}

/// A declared `moCompRefPlane_c` record: the plane it names, the end of the
/// record, and where the u32 before a padded record lies, which counts as a
/// feature number only inside the interval read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeclaredRecord {
    source: PlaneSource,
    end: usize,
    before_at: Option<usize>,
}

pub(crate) struct CompactReferencePlaneIndex {
    payload_len: usize,
    /// The end of the lane's first `moCompRefPlane_c` class name.
    class_end: Option<usize>,
    declared: Vec<(usize, DeclaredRecord)>,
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
                if let Some(record) = declared_record(payload, start, class_end) {
                    declared.push(record);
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
        declared.sort_by_key(|(start, _)| *start);
        declared.dedup_by_key(|(start, _)| *start);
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

    /// The principal-plane component records that lie wholly in
    /// `[start, end)`.
    fn principal_records_in(
        &self,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = &PrincipalRecord> + '_ {
        records_in_range(
            &self.principal_components,
            start,
            end,
            COMPACT_COMPONENT_PLANE_RECORD_LEN,
            |(offset, _)| *offset,
        )
        .iter()
        .map(|(_, record)| record)
        .filter(move |record| record.end <= end)
    }

    /// The placement that the principal-plane component records lying wholly
    /// in `[start, end)` give, when the interval holds at least one, all
    /// name one plane, and the interval holds no custom component frame
    /// (`sldprt.md` §2). Records that turn the plane's axes in different ways
    /// give the plane's principal frame, marked as assumed.
    pub(super) fn principal_profile_plane(
        &self,
        start: usize,
        end: usize,
    ) -> Option<PrincipalPlacement> {
        if self.component_frames_in(start, end, start).next().is_some() {
            return None;
        }
        let mut records = self.principal_records_in(start, end);
        let first = *records.next()?;
        let mut placement = PrincipalPlacement {
            plane: first.plane,
            frame: first.frame,
            inward: first.inward,
            axes_assumed: false,
        };
        for record in records {
            if record.plane != first.plane {
                return None;
            }
            placement.inward &= record.inward;
            if record.frame != first.frame {
                placement.axes_assumed = true;
            }
        }
        if placement.axes_assumed {
            placement.frame = principal_sketch_frame(first.plane);
            placement.inward = false;
        }
        Some(placement)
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

    /// Whether the profile `[start, end)` or the preceding object from
    /// `context_start` holds a component frame record that can place the
    /// profile.
    pub(super) fn has_component_frame(&self, [context_start, start, end]: [usize; 3]) -> bool {
        self.component_frames_in(context_start.min(start), end, start)
            .next()
            .is_some()
    }

    /// Whether a component frame record of the profile `[start, end)` with the
    /// trailer-kind word `3` places it (open item DI-73).
    pub(super) fn placed_by_kind_three(&self, start: usize, end: usize) -> bool {
        self.component_frames_in(start, end, start)
            .any(|record| record.kind_three)
    }

    /// The component frame records that lie wholly in `[start, end)`. A
    /// record with the trailer-kind word `3` counts only from `own`, the
    /// start of the profile object that it places.
    fn component_frames_in(
        &self,
        start: usize,
        end: usize,
        own: usize,
    ) -> impl Iterator<Item = &ComponentFrame> + '_ {
        let first = self
            .component_frames
            .partition_point(|(offset, _)| *offset < start);
        self.component_frames[first..]
            .iter()
            .take_while(move |(offset, _)| *offset < end)
            .filter(move |(offset, record)| {
                record.end <= end && (!record.kind_three || *offset >= own)
            })
            .map(|(_, record)| record)
    }

    pub(super) fn preserved_principal_fallback(
        &self,
        start: usize,
        end: usize,
    ) -> Option<PlaneFrame> {
        self.principal_records_in(start, end)
            .next()
            .map(|_| front_lane_fallback_frame())
    }

    /// The declared records that lie wholly in `[start, end)` and follow the
    /// lane's class name. A lane that writes the class name writes it once,
    /// ahead of its records of the class, so a record need not hold the name
    /// in its own object (`sldprt.md` §2). A lane without the name yields none
    /// (DI-73).
    fn declared_in(&self, start: usize, end: usize) -> impl Iterator<Item = PlaneSource> + '_ {
        let records = match self.class_end {
            Some(class_end) => {
                let start = start.max(class_end);
                let first = self.declared.partition_point(|(offset, _)| *offset < start);
                let stop = self.declared.partition_point(|(offset, _)| *offset < end);
                &self.declared[first..stop.max(first)]
            }
            None => &self.declared[..0],
        };
        records
            .iter()
            .filter(move |(_, record)| record.end <= end)
            .map(move |(_, record)| match record.source {
                PlaneSource::Padded { plane, .. }
                    if record.before_at.is_none_or(|before_at| before_at < start) =>
                {
                    PlaneSource::Padded {
                        plane,
                        before: None,
                    }
                }
                source => source,
            })
    }

    fn declared_source(
        &self,
        start: usize,
        end: usize,
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<PlaneSource> {
        agreed_source(self.declared_in(start, end), plane_frames)
    }

    /// Whether `[start, end)` holds a plane record of any form read here: a
    /// declared record, a component frame record, or a principal-plane
    /// component record.
    pub(super) fn holds_plane_record(&self, start: usize, end: usize) -> bool {
        self.declared_in(start, end).next().is_some()
            || self.component_frames_in(start, end, start).next().is_some()
            || self.principal_records_in(start, end).next().is_some()
    }

    /// The one plane that the declared and component frame records of
    /// `[start, end)` name, the padded records resolved through
    /// `plane_frames`.
    pub(super) fn reference_source(
        &self,
        start: usize,
        end: usize,
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<PlaneSource> {
        self.reference_source_from([start, end], start, plane_frames)
    }

    /// `reference_source` of `[start, end)` where the profile object that a
    /// record with the trailer-kind word `3` places starts at `own`.
    fn reference_source_from(
        &self,
        [start, end]: [usize; 2],
        own: usize,
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<PlaneSource> {
        if start > end || end > self.payload_len {
            return None;
        }
        let components = self
            .component_frames_in(start, end, own)
            .map(|record| record.source)
            .filter(|source| *source != 0)
            .map(PlaneSource::Feature);
        agreed_source(self.declared_in(start, end).chain(components), plane_frames)
    }

    fn lane_source(&self, plane_frames: &HashMap<u32, SketchPlaneFrame>) -> Option<PlaneSource> {
        self.declared_source(0, self.payload_len, plane_frames)
            .or_else(|| {
                self.reference_source_from([0, self.payload_len], self.payload_len, plane_frames)
            })
    }

    /// Return the reference plane source for a profile.
    pub(super) fn profile_source(
        &self,
        [context_start, profile_start, profile_end]: [usize; 3],
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<PlaneSource> {
        self.profile_source_route([context_start, profile_start, profile_end], plane_frames)
            .map(|(source, _)| source)
    }

    /// The reference plane source for a profile and the interval it came from.
    pub(super) fn profile_source_route(
        &self,
        [context_start, profile_start, profile_end]: [usize; 3],
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<(PlaneSource, SourceRoute)> {
        if let Some(source) = self.reference_source(profile_start, profile_end, plane_frames) {
            return Some((source, SourceRoute::Profile));
        }
        if let Some(source) =
            self.reference_source_from([context_start, profile_end], profile_start, plane_frames)
        {
            return Some((source, SourceRoute::Context));
        }
        self.lane_source(plane_frames)
            .map(|source| (source, SourceRoute::Lane))
    }

    pub(crate) fn profile_declared_source(
        &self,
        [context_start, profile_start, profile_end]: [usize; 3],
        plane_frames: &HashMap<u32, SketchPlaneFrame>,
    ) -> Option<PlaneSource> {
        self.declared_source(profile_start, profile_end, plane_frames)
            .or_else(|| self.declared_source(context_start, profile_end, plane_frames))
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
            let mut records = self.component_frames_in(start, profile_end, profile_start);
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

    /// Whether the records that place a profile, where they store `frame`,
    /// turn it by a half turn about its u-axis or its v-axis: the normal of
    /// such a sketch points into the face it lies on (`sldprt.md` §2). The
    /// component frame records decide, else the principal-plane component
    /// records of the profile object. Records that disagree give `false`.
    pub(super) fn inward_normal(&self, interval: [usize; 3], frame: PlaneFrame) -> bool {
        let [_, profile_start, profile_end] = interval;
        let Some((start, placed)) = self.placing_records(interval) else {
            return self
                .principal_profile_plane(profile_start, profile_end)
                .is_some_and(|placement| placement.frame == frame && placement.inward);
        };
        let mut records = self.component_frames_in(start, profile_end, profile_start);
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

/// The one plane that `sources` name: the source that they all are, else
/// the feature number that they all resolve to through `plane_frames`, so
/// that a padded record and an unpadded record of one plane agree. Padded
/// records alone keep their selector.
fn agreed_source(
    sources: impl Iterator<Item = PlaneSource>,
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
) -> Option<PlaneSource> {
    let sources = sources.collect::<Vec<_>>();
    let (&first, rest) = sources.split_first()?;
    if rest.iter().all(|source| *source == first) {
        return Some(first);
    }
    let feature = first.feature(plane_frames)?;
    if !rest
        .iter()
        .all(|source| source.feature(plane_frames) == Some(feature))
    {
        return None;
    }
    Some(
        if sources
            .iter()
            .any(|source| matches!(source, PlaneSource::Feature(_)))
        {
            PlaneSource::Feature(feature)
        } else {
            first
        },
    )
}

/// Where the second frame of a record with `00 01 00` after its first frame
/// lies, by its flag byte: flag `0` (`translation`) or flag `1` (`rotation`).
struct SecondFrameLayout {
    marker: std::ops::Range<usize>,
    flag: usize,
    translation: SecondFormLayout,
    rotation: SecondFormLayout,
}

/// The fields of one second-frame form: the record length, the rotation (or
/// none), the translation and whether it can move the origin within the
/// sketch plane, the scale, the zero byte, the trailer-kind word and the
/// sentinel.
struct SecondFormLayout {
    len: usize,
    basis: Option<usize>,
    translation: usize,
    in_plane_translation: bool,
    scale: usize,
    reserved: usize,
    kind: usize,
    sentinel: usize,
}

const COMPONENT_SECOND_FRAME: SecondFrameLayout = SecondFrameLayout {
    marker: second_translation::SECOND_MARKER..second_translation::SECOND_FLAG,
    flag: second_translation::SECOND_FLAG,
    translation: SecondFormLayout {
        len: second_translation::LEN,
        basis: None,
        translation: second_translation::SECOND_TRANSLATION,
        in_plane_translation: false,
        scale: second_translation::SECOND_SCALE,
        reserved: second_translation::TRAILER_RESERVED,
        kind: second_translation::TRAILER_KIND,
        sentinel: second_translation::TRAILER_SENTINEL,
    },
    rotation: SecondFormLayout {
        len: second_rotation::LEN,
        basis: Some(second_rotation::SECOND_BASIS),
        translation: second_rotation::SECOND_TRANSLATION,
        in_plane_translation: true,
        scale: second_rotation::SECOND_SCALE,
        reserved: second_rotation::TRAILER_RESERVED,
        kind: second_rotation::TRAILER_KIND,
        sentinel: second_rotation::TRAILER_SENTINEL,
    },
};

const PRINCIPAL_SECOND_FRAME: SecondFrameLayout = SecondFrameLayout {
    marker: principal_second_translation::SECOND_MARKER..principal_second_translation::SECOND_FLAG,
    flag: principal_second_translation::SECOND_FLAG,
    translation: SecondFormLayout {
        len: principal_second_translation::LEN,
        basis: None,
        translation: principal_second_translation::SECOND_TRANSLATION,
        in_plane_translation: false,
        scale: principal_second_translation::SECOND_SCALE,
        reserved: principal_second_translation::TRAILER_RESERVED,
        kind: principal_second_translation::TRAILER_KIND,
        sentinel: principal_second_translation::TRAILER_SENTINEL,
    },
    rotation: SecondFormLayout {
        len: principal_second_rotation::LEN,
        basis: Some(principal_second_rotation::SECOND_BASIS),
        translation: principal_second_rotation::SECOND_TRANSLATION,
        in_plane_translation: false,
        scale: principal_second_rotation::SECOND_SCALE,
        reserved: principal_second_rotation::TRAILER_RESERVED,
        kind: principal_second_rotation::TRAILER_KIND,
        sentinel: principal_second_rotation::TRAILER_SENTINEL,
    },
};

/// The second rotations a record form admits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SecondRotation {
    /// The identity or a half turn about one axis of the first frame.
    IdentityOrHalfTurn,
    /// These, or any turn about the normal of the first frame.
    AlsoAboutNormal,
}

/// The trailer-kind words of the component frame records.
const COMPONENT_TRAILER_KINDS: &[u32] = &[3, 4];
/// The trailer-kind words of the principal-plane component records.
const PRINCIPAL_TRAILER_KINDS: &[u32] = &[2, 3, 4];

/// Whether `bytes` holds zero bytes over `reserved`, a trailer-kind word of
/// `kinds` at `kind` and the sentinel `0xffffffff` at `sentinel`.
fn trailer_reads(
    bytes: &[u8],
    reserved: std::ops::Range<usize>,
    kind: usize,
    sentinel: usize,
    kinds: &[u32],
) -> bool {
    bytes
        .get(reserved)
        .is_some_and(|zeros| zeros.iter().all(|byte| *byte == 0))
        && View::u32_le_at(bytes, kind).is_some_and(|word| kinds.contains(&word))
        && View::u32_le_at(bytes, sentinel) == Some(u32::MAX)
}

/// The largest offset, in metres, along the normal that the translation of a
/// rotated second frame can store.
const SECOND_TRANSLATION_NORMAL_EPS_M: f64 = 1e-9;

/// The length and the inward mark of a record whose first frame is followed
/// by `00 01 00` and a second frame (`layout`): flag `0` with no rotation, or
/// flag `1` with a rotation that `rule` admits; then a zero translation, or
/// one within the sketch plane where the form admits it, the scale `1`, one
/// zero byte and a trailer of `kinds`. `None` where the marker is absent or
/// the second frame does not read. The mark is whether the rotation is a
/// half turn about the u-axis or the v-axis: one that negates the normal.
fn second_frame(
    bytes: &[u8],
    layout: &SecondFrameLayout,
    rule: SecondRotation,
    kinds: &[u32],
) -> Option<(usize, bool)> {
    if bytes.get(layout.marker.clone()) != Some(&[0, 1, 0]) {
        return None;
    }
    let (form, inward) = match bytes.get(layout.flag)? {
        0 => (&layout.translation, false),
        1 => {
            let rotation = read_matrix(bytes, layout.rotation.basis?)?;
            let admitted = identity_or_half_turn(rotation)
                || (rule == SecondRotation::AlsoAboutNormal && turn_about_normal(rotation));
            if !admitted {
                return None;
            }
            (&layout.rotation, rotation[8] < 0.0)
        }
        _ => return None,
    };
    let bytes = bytes.get(..form.len)?;
    let translation = read_vector(bytes, form.translation)?;
    let translation_reads = if form.in_plane_translation {
        translation[2].abs() <= SECOND_TRANSLATION_NORMAL_EPS_M
    } else {
        translation == [0.0; 3]
    };
    (translation_reads
        && View::f64_le_at(bytes, form.scale) == Some(1.0)
        && trailer_reads(
            bytes,
            form.reserved..form.kind,
            form.kind,
            form.sentinel,
            kinds,
        ))
    .then_some((form.len, inward))
}

/// Whether the row-major rotation is a proper rotation that keeps the third
/// axis: its third row and column are `(0, 0, 1)`.
fn turn_about_normal(rotation: [f64; 9]) -> bool {
    [rotation[2], rotation[5], rotation[6], rotation[7]]
        .iter()
        .all(|value| *value == 0.0)
        && rotation[8] == 1.0
        && axes_frame(rotation, [0.0; 3]).is_some()
}

/// The principal-plane component record that starts at `start` (`sldprt.md`
/// §2): a nonzero u32 at +0, the selector `2` (Top) or `1` (Right), the
/// matrix-present byte `1`, a row-major orthonormal right-handed matrix whose
/// normal column is the normal of the plane the selector names, a zero
/// translation and the scale `1`, then the trailer or a second frame. The
/// matrix's u-axis and v-axis columns are the sketch's axes: the principal
/// frame's axes, or these axes turned about the normal.
fn principal_record(payload: &[u8], start: usize) -> Option<PrincipalRecord> {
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
    let (len, inward) = if bytes.get(PRINCIPAL_SECOND_FRAME.marker.clone()) == Some(&[0, 1, 0]) {
        second_frame(
            bytes,
            &PRINCIPAL_SECOND_FRAME,
            SecondRotation::AlsoAboutNormal,
            PRINCIPAL_TRAILER_KINDS,
        )?
    } else {
        let bytes = bytes.get(..principal_component::LEN)?;
        trailer_reads(
            bytes,
            principal_component::TRAILER_RESERVED..principal_component::TRAILER_KIND,
            principal_component::TRAILER_KIND,
            principal_component::TRAILER_SENTINEL,
            PRINCIPAL_TRAILER_KINDS,
        )
        .then_some((principal_component::LEN, false))?
    };
    Some(PrincipalRecord {
        plane,
        frame: (origin, normal, u_axis),
        inward,
        end: start + len,
    })
}

/// The least u32 at +0 that the padded form of the declared record reads as
/// a time stamp, where the u32 at +4 is zero (`sldprt.md` §2).
const PADDED_TIME_STAMP_MIN: u32 = 0x0100_0000;
/// The greatest u32 before a padded declared record that it reads as a
/// feature number.
const PADDED_FEATURE_NUMBER_MAX: u32 = 0xffff;

/// The declared record that starts at `start` (`sldprt.md` §2) and its index
/// entry. The unpadded record stores the plane's feature number at +0, a
/// nonzero identity at +4 and `00 00 03 00` at +8. The padded record stores
/// a time stamp at +0, a zero u32 at +4, a zero u16 at +8 and the
/// principal-plane selector at +10 (`3` Front, `2` Top, `1` Right), and the
/// u32 before it can be the plane's feature number.
fn declared_record(
    payload: &[u8],
    start: usize,
    class_end: Option<usize>,
) -> Option<(usize, DeclaredRecord)> {
    let bytes = payload.get(start..start + COMPACT_REFERENCE_PLANE_RECORD_LEN)?;
    let first = View::u32_le_at(bytes, 0)?;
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
    if !common || first == 0 || bytes.get(8..10) != Some(&[0, 0]) {
        return None;
    }
    let end = start + COMPACT_REFERENCE_PLANE_RECORD_LEN;
    if bytes.get(4..8) != Some(&[0; 4]) {
        return (bytes.get(10..12) == Some(&[3, 0])).then_some((
            start,
            DeclaredRecord {
                source: PlaneSource::Feature(first),
                end,
                before_at: None,
            },
        ));
    }
    if first < PADDED_TIME_STAMP_MIN || first == u32::MAX {
        return None;
    }
    let plane = match View::u16_le_at(bytes, 10)? {
        3 => PrincipalPlane::Front,
        2 => PrincipalPlane::Top,
        1 => PrincipalPlane::Right,
        _ => return None,
    };
    let before_at = start
        .checked_sub(4)
        .filter(|at| class_end.is_some_and(|class_end| *at >= class_end));
    let before = before_at
        .and_then(|at| View::u32_le_at(payload, at))
        .filter(|before| (1..=PADDED_FEATURE_NUMBER_MAX).contains(before));
    Some((
        start,
        DeclaredRecord {
            source: PlaneSource::Padded { plane, before },
            end,
            before_at,
        },
    ))
}

#[cfg(test)]
fn compact_reference_plane_source(payload: &[u8]) -> Option<PlaneSource> {
    CompactReferencePlaneIndex::new(payload).reference_source(0, payload.len(), &HashMap::new())
}

/// The component frame record that starts at `start` (`sldprt.md` §2): the
/// single-frame form (`compact_component_plane_frame`), a second-frame form
/// (`compact_component_plane_second_translation`,
/// `compact_component_plane_second_rotation`) or the matrix-free form
/// (`compact_offset_front_plane_component`).
fn component_frame_record(payload: &[u8], start: usize) -> Option<ComponentFrame> {
    let bytes = payload.get(start..)?;
    let source = View::u32_le_at(bytes, component_frame::SOURCE)?;
    let (len, frame, inward, kind_three) = if bytes.get(component_frame::MATRIX_PRESENT)? == &1 {
        matrix_frame_record(bytes)?
    } else {
        (offset_front::LEN, offset_front_frame(bytes)?, false, false)
    };
    Some(ComponentFrame {
        source,
        end: start + len,
        frame,
        inward,
        kind_three,
    })
}

/// The length and sketch frame of a component frame record with a matrix:
/// its first frame (`first_frame`), then the trailer or a second frame. The
/// first flag is whether the second frame is a half turn about the u-axis or
/// the v-axis; the second is whether the record is a single-frame record
/// with the trailer-kind word `3`.
fn matrix_frame_record(bytes: &[u8]) -> Option<(usize, PlaneFrame, bool, bool)> {
    let frame = first_frame(bytes)?;
    if bytes.get(COMPONENT_SECOND_FRAME.marker.clone()) == Some(&[0, 1, 0]) {
        let (len, inward) = second_frame(
            bytes,
            &COMPONENT_SECOND_FRAME,
            SecondRotation::IdentityOrHalfTurn,
            COMPONENT_TRAILER_KINDS,
        )?;
        return Some((len, frame, inward, false));
    }
    let trailer = bytes.get(..component_frame::LEN)?;
    trailer_reads(
        trailer,
        component_frame::TRAILER_RESERVED..component_frame::TRAILER_KIND,
        component_frame::TRAILER_KIND,
        component_frame::TRAILER_SENTINEL,
        COMPONENT_TRAILER_KINDS,
    )
    .then(|| {
        let kind_three = View::u32_le_at(trailer, component_frame::TRAILER_KIND) == Some(3);
        (component_frame::LEN, frame, false, kind_three)
    })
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
pub(crate) fn principal_sketch_frame(plane: PrincipalPlane) -> (Point3, Vector3, Vector3) {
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
    Principal(PrincipalPlane),
    /// The frame is the principal Top plane that the profile's feature-input
    /// plane reference names.
    TopReference,
    /// The frame is the plane that the plane reference of the object before
    /// the profile in the lane names. `own_records` is whether the profile's
    /// own object holds plane records, which then give no single plane.
    Borrowed { own_records: bool },
    /// The frame is the plane that the lane's default reference names.
    /// `own_records` is whether the profile's own object holds plane records,
    /// which then give no single plane.
    LaneDefault { own_records: bool },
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
    /// Principal-plane component records of the profile's own object name
    /// one plane but turn its axes in different ways; the frame is the
    /// plane's principal frame (`sldprt.md` §2).
    PrincipalAxesAssumed(PrincipalPlane),
    /// A padded declared record of the profile's own object names the plane
    /// by its selector (`sldprt.md` §2).
    PaddedReference(PrincipalPlane),
    /// A single-frame component frame record of the profile's own object with
    /// the trailer-kind word `3` gives the frame (open item DI-73).
    KindThreeFrame,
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
            (PrincipalPlane::Front, "the Front plane"),
            (PrincipalPlane::Top, "the Top plane"),
            (PrincipalPlane::Right, "the Right plane"),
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
        let top = principal_sketch_frame(PrincipalPlane::Top);
        let mut top_reference = crate::loss::NamedCount::default();
        let mut borrowed = PlaneGroups::default();
        let mut borrowed_over_own = PlaneGroups::default();
        let mut lane_default = PlaneGroups::default();
        let mut lane_default_over_own = PlaneGroups::default();
        let mut lane_frame = PlaneGroups::default();
        let mut front_fallback = crate::loss::NamedCount::default();
        let mut face_class = PlaneGroups::default();
        let mut axes_assumed = PlaneGroups::default();
        let mut padded = PlaneGroups::default();
        let mut kind_three = PlaneGroups::default();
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
                Some(PlaneBinding::LaneDefault { own_records: false }) => {
                    lane_default.push(placement, name);
                }
                Some(PlaneBinding::LaneDefault { own_records: true }) => {
                    lane_default_over_own.push(placement, name);
                }
                Some(PlaneBinding::LaneFrame) => lane_frame.push(placement, name),
                Some(PlaneBinding::FrontFallback) => front_fallback.push(name),
                Some(PlaneBinding::FaceClassAssumed) => face_class.push(placement, name),
                Some(PlaneBinding::PrincipalAxesAssumed(_)) => axes_assumed.push(placement, name),
                Some(PlaneBinding::PaddedReference(_)) => padded.push(placement, name),
                Some(PlaneBinding::KindThreeFrame) => kind_three.push(placement, name),
                _ => {}
            }
        }
        let mut routes = Vec::new();
        if borrowed.count() > 0 {
            routes.push(format!(
                "{} take the plane that the plane reference of the object before them in the lane \
                 names, and neither their own object nor a plane object that the plane pointer of \
                 their sketch names holds a plane record the decoder reads, and the object before \
                 them in the lane is not a reference plane whose frame the decoder reads \
                 ({borrowed})",
                borrowed.count(),
            ));
        }
        if borrowed_over_own.count() > 0 {
            routes.push(format!(
                "{} take the plane that the plane reference of the object before them in the lane \
                 names, because the plane records of their own object give no single plane and no \
                 plane object that the plane pointer of their sketch names gives one \
                 ({borrowed_over_own})",
                borrowed_over_own.count(),
            ));
        }
        if lane_default.count() > 0 {
            routes.push(format!(
                "{} take the plane that the lane's default plane reference names, and neither their \
                 own object nor a plane object that the plane pointer of their sketch names holds a \
                 plane record the decoder reads ({lane_default})",
                lane_default.count(),
            ));
        }
        if lane_default_over_own.count() > 0 {
            routes.push(format!(
                "{} take the plane that the lane's default plane reference names, because the plane \
                 records of their own object give no single plane and no plane object that the \
                 plane pointer of their sketch names gives one ({lane_default_over_own})",
                lane_default_over_own.count(),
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
        if axes_assumed.count() > 0 {
            routes.push(format!(
                "{} lie on the principal plane that the principal-plane component records of \
                 their own object name, with that plane's principal axes, because the records \
                 turn the plane's axes in different ways (sldprt.md §2) ({axes_assumed})",
                axes_assumed.count(),
            ));
        }
        if padded.count() > 0 {
            routes.push(format!(
                "{} lie on the principal plane that the selector of a padded declared \
                 `moCompRefPlane_c` record of their own object names: a record whose u32 at +4 \
                 is zero and whose u32 at +0 is a time stamp is taken for the padded form \
                 (sldprt.md §2) ({padded})",
                padded.count(),
            ));
        }
        if kind_three.count() > 0 {
            routes.push(format!(
                "{} take the frame of a single-frame component frame record of their own object \
                 whose trailer-kind word is `3`, open item DI-73 ({kind_three})",
                kind_three.count(),
            ));
        }
        let total = borrowed.count()
            + borrowed_over_own.count()
            + lane_default.count()
            + lane_default_over_own.count()
            + top_reference.count()
            + lane_frame.count()
            + front_fallback.count()
            + face_class.count()
            + axes_assumed.count()
            + padded.count()
            + kind_three.count();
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
