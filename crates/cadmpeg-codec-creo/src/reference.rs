// SPDX-License-Identifier: Apache-2.0
//! Model-space reference entities from `MdlRefInfo`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_in;

use crate::scalar::{self, ScalarCache};
use crate::vecmath::{dot, normalize_with_length};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};

const EPS_ELLIPSE_FRAME_ORTHONORMAL: f64 = 1.0e-9;
const EPS_ENDPOINT_AGREEMENT: f64 = 1.0e-9;
const EPS_RADIUS_AGREEMENT: f64 = 1.0e-9;
const EPS_PLANE_RESIDUAL: f64 = 1.0e-9;
const EPS_EQUAL_RADII_RELATIVE: f64 = 1.0e-12;
const EPS_ORIENTATION_NONZERO: f64 = 1.0e-12;
const EPS_LINE_NONZERO: f64 = 1.0e-12;
const EPS_CIRCLE_NORMAL_NONZERO: f64 = 1.0e-12;
const EPS_DIAMETER_PLANAR: f64 = 1.0e-10;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReferenceLineKind {
    Line,
    Line3d {
        entity_id: u32,
        original_length: PositiveReal,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceLine {
    kind: ReferenceLineKind,
    start: FinitePoint3,
    end: FinitePoint3,
    pub(crate) offset: usize,
}

impl ReferenceLine {
    pub(crate) fn try_new(
        kind: ReferenceLineKind,
        start: FinitePoint3,
        end: FinitePoint3,
        offset: usize,
    ) -> Option<Self> {
        let first: [f64; 3] = start.get().into();
        let last: [f64; 3] = end.get().into();
        let distance = (0..3).fold(0.0_f64, |norm, axis| norm.hypot(last[axis] - first[axis]));
        if !distance.is_finite() || distance <= EPS_LINE_NONZERO {
            return None;
        }
        if let ReferenceLineKind::Line3d {
            original_length, ..
        } = &kind
        {
            let scale = distance.max(original_length.get()).max(1.0);
            if (distance - original_length.get()).abs() > EPS_ENDPOINT_AGREEMENT * scale {
                return None;
            }
        }
        Some(Self {
            kind,
            start,
            end,
            offset,
        })
    }
    pub(crate) fn kind(&self) -> &ReferenceLineKind {
        &self.kind
    }
    pub(crate) fn start(&self) -> FinitePoint3 {
        self.start
    }
    pub(crate) fn end(&self) -> FinitePoint3 {
        self.end
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ReferenceCircleCenter {
    Stored(FinitePoint3),
    Diameter,
}

#[derive(Debug, Clone, PartialEq)]
enum CircleCenter {
    Stored(FinitePoint3),
    EndpointMidpoint(FinitePoint3),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceCircle {
    pub(crate) entity_id: u32,
    center: CircleCenter,
    radius: PositiveLength,
    axis: UnitVector3,
    start: FinitePoint3,
    end: FinitePoint3,
    pub(crate) offset: usize,
}

impl ReferenceCircle {
    pub(crate) fn try_new(
        entity_id: u32,
        center: ReferenceCircleCenter,
        radius: PositiveLength,
        axis: UnitVector3,
        endpoints: [FinitePoint3; 2],
        offset: usize,
    ) -> Option<Self> {
        let [first, second] = endpoints.map(|point| <[f64; 3]>::from(point.get()));
        let center = match center {
            ReferenceCircleCenter::Stored(point) => CircleCenter::Stored(point),
            ReferenceCircleCenter::Diameter => {
                let delta = std::array::from_fn::<_, 3, _>(|lane| second[lane] - first[lane]);
                let diameter = delta.iter().fold(0.0_f64, |norm, value| norm.hypot(*value));
                let scale = radius.get().max(diameter).max(1.0);
                if axis != UnitVector3::Z_AXIS
                    || !diameter.is_finite()
                    || delta[2].abs() > EPS_DIAMETER_PLANAR * scale
                    || (diameter - 2.0 * radius.get()).abs() > EPS_RADIUS_AGREEMENT * scale
                {
                    return None;
                }
                let midpoint = std::array::from_fn::<_, 3, _>(|lane| {
                    let sum = first[lane] + second[lane];
                    if sum.is_finite() {
                        sum * 0.5
                    } else {
                        f64::midpoint(first[lane], second[lane])
                    }
                });
                CircleCenter::EndpointMidpoint(FinitePoint3::new(midpoint.into())?)
            }
        };
        let center_point = match center {
            CircleCenter::Stored(point) | CircleCenter::EndpointMidpoint(point) => point,
        };
        let plane_tolerance = match center {
            CircleCenter::Stored(_) => EPS_PLANE_RESIDUAL,
            CircleCenter::EndpointMidpoint(_) => EPS_DIAMETER_PLANAR,
        };
        let origin: [f64; 3] = center_point.get().into();
        let normal: [f64; 3] = (*axis.as_raw()).into();
        for endpoint in [first, second] {
            let delta = std::array::from_fn::<_, 3, _>(|lane| endpoint[lane] - origin[lane]);
            let distance = delta.iter().fold(0.0_f64, |norm, value| norm.hypot(*value));
            let scale = distance.max(radius.get()).max(1.0);
            let plane = dot(delta, normal);
            if !distance.is_finite()
                || !plane.is_finite()
                || (distance - radius.get()).abs() > EPS_RADIUS_AGREEMENT * scale
                || plane.abs() > plane_tolerance * scale
            {
                return None;
            }
        }
        Some(Self {
            entity_id,
            center,
            radius,
            axis,
            start: endpoints[0],
            end: endpoints[1],
            offset,
        })
    }
    pub(crate) fn center(&self) -> FinitePoint3 {
        match self.center {
            CircleCenter::Stored(point) | CircleCenter::EndpointMidpoint(point) => point,
        }
    }
    pub(crate) fn center_stored(&self) -> bool {
        matches!(self.center, CircleCenter::Stored(_))
    }
    pub(crate) fn radius(&self) -> PositiveLength {
        self.radius
    }
    pub(crate) fn axis(&self) -> UnitVector3 {
        self.axis
    }
    pub(crate) fn start(&self) -> FinitePoint3 {
        self.start
    }
    pub(crate) fn end(&self) -> FinitePoint3 {
        self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConicType {
    Ellipse,
    Other(OtherConicType),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OtherConicType(u32);

impl From<u32> for ConicType {
    fn from(value: u32) -> Self {
        match value {
            30 => Self::Ellipse,
            value => Self::Other(OtherConicType(value)),
        }
    }
}

impl serde::Serialize for ConicType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(match self {
            Self::Ellipse => 30,
            Self::Other(value) => value.0,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceConic {
    pub(crate) entity_id: u32,
    pub(crate) type_id: ConicType,
    pub(crate) flip: u32,
    pub(crate) start: FinitePoint3,
    pub(crate) end: FinitePoint3,
    pub(crate) parameter_start: Option<FiniteReal>,
    pub(crate) parameter_end: Option<FiniteReal>,
    pub(crate) coefficient_1: FiniteReal,
    pub(crate) coefficient_2: FiniteReal,
    pub(crate) local_system: Option<cadmpeg_ir::scalar::FiniteVector<12>>,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceEllipse {
    pub(crate) source_entity_id: u32,
    center: FinitePoint3,
    axis: UnitVector3,
    major_direction: UnitVector3,
    major_radius: PositiveLength,
    minor_radius: PositiveLength,
    pub(crate) offset: usize,
}

impl ReferenceEllipse {
    pub(crate) fn try_new(
        source_entity_id: u32,
        center: FinitePoint3,
        axis: UnitVector3,
        major_direction: UnitVector3,
        radii: [PositiveLength; 2],
        offset: usize,
    ) -> Option<Self> {
        let normal: [f64; 3] = (*axis.as_raw()).into();
        let major: [f64; 3] = (*major_direction.as_raw()).into();
        if dot(normal, major).abs() > EPS_ELLIPSE_FRAME_ORTHONORMAL
            || radii[0].get() < radii[1].get()
        {
            return None;
        }
        Some(Self {
            source_entity_id,
            center,
            axis,
            major_direction,
            major_radius: radii[0],
            minor_radius: radii[1],
            offset,
        })
    }
    pub(crate) fn center(&self) -> FinitePoint3 {
        self.center
    }
    pub(crate) fn axis(&self) -> UnitVector3 {
        self.axis
    }
    pub(crate) fn major_direction(&self) -> UnitVector3 {
        self.major_direction
    }
    pub(crate) fn major_radius(&self) -> PositiveLength {
        self.major_radius
    }
    pub(crate) fn minor_radius(&self) -> PositiveLength {
        self.minor_radius
    }
}

/// The ellipse that a conic row states, when its frame, radii and end points agree.
pub(crate) fn ellipse_carrier(conic: &ReferenceConic) -> Option<ReferenceEllipse> {
    if conic.type_id != ConicType::Ellipse {
        return None;
    }
    let frame = conic.local_system?;
    let center_checked = frame.three_at(9).map(FinitePoint3::from)?;
    let frame = frame.get();
    let center = [frame[9], frame[10], frame[11]];
    let first_frame = [frame[0], frame[1], frame[2]];
    let second_frame = [frame[3], frame[4], frame[5]];
    let (first_frame_unit, first_length) = normalize_with_length(first_frame)?;
    let (second_frame_unit, second_length) = normalize_with_length(second_frame)?;
    let first_frame: [f64; 3] = (*first_frame_unit.as_raw()).into();
    let second_frame: [f64; 3] = (*second_frame_unit.as_raw()).into();
    let endpoints: [[f64; 3]; 2] = [conic.start.get().into(), conic.end.get().into()];
    let scale = center
        .iter()
        .chain(endpoints[0].iter())
        .chain(endpoints[1].iter())
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    if (first_length - 1.0).abs() > EPS_ELLIPSE_FRAME_ORTHONORMAL
        || (second_length - 1.0).abs() > EPS_ELLIPSE_FRAME_ORTHONORMAL
        || dot(first_frame, second_frame).abs() > EPS_ELLIPSE_FRAME_ORTHONORMAL
    {
        return None;
    }
    let (axis_unit, _) = normalize_with_length(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(first_frame)
            .cross(cadmpeg_ir::math::Vector3::from(second_frame)),
    ))?;
    let axis: [f64; 3] = (*axis_unit.as_raw()).into();
    let first_coefficient = PositiveLength::new(conic.coefficient_1.get().abs())?;
    let second_coefficient = PositiveLength::new(conic.coefficient_2.get().abs())?;
    let (major_radius, minor_radius) = if first_coefficient.get() >= second_coefficient.get() {
        (first_coefficient, second_coefficient)
    } else {
        (second_coefficient, first_coefficient)
    };
    let radii = [first_coefficient.get(), second_coefficient.get()];
    let endpoint_deltas =
        endpoints.map(|endpoint| std::array::from_fn(|index| endpoint[index] - center[index]));
    let antipodal_major_direction = (|| {
        let (first_direction, first_radius) = normalize_with_length(endpoint_deltas[0])?;
        let first_direction_raw: [f64; 3] = (*first_direction.as_raw()).into();
        let (_, second_radius) = normalize_with_length(endpoint_deltas[1])?;
        ((0..3).all(|index| {
            (endpoint_deltas[0][index] + endpoint_deltas[1][index]).abs()
                <= EPS_ENDPOINT_AGREEMENT * scale
        }) && dot(first_direction_raw, axis).abs() <= EPS_ENDPOINT_AGREEMENT
            && (first_radius - second_radius).abs() <= EPS_RADIUS_AGREEMENT * scale)
            .then_some(())?;
        let radius_scale = major_radius.get().max(1.0);
        if (first_radius - major_radius.get()).abs() <= EPS_RADIUS_AGREEMENT * radius_scale {
            Some(first_direction)
        } else if (first_radius - minor_radius.get()).abs() <= EPS_RADIUS_AGREEMENT * radius_scale {
            normalize_with_length(<[f64; 3]>::from(
                cadmpeg_ir::math::Vector3::from(first_direction_raw)
                    .cross(cadmpeg_ir::math::Vector3::from(axis)),
            ))
            .map(|(direction, _)| direction)
        } else {
            None
        }
    })();
    let ellipse = |major_direction| {
        ReferenceEllipse::try_new(
            conic.entity_id,
            center_checked,
            axis_unit,
            major_direction,
            [major_radius, minor_radius],
            conic.offset,
        )
    };
    if let Some(major_direction) = antipodal_major_direction {
        return ellipse(major_direction);
    }
    let mapping_is_valid = |first_radius: f64, second_radius: f64| {
        endpoints.iter().all(|endpoint| {
            let delta = std::array::from_fn(|index| endpoint[index] - center[index]);
            let first = dot(delta, first_frame);
            let second = dot(delta, second_frame);
            let plane = dot(delta, axis);
            plane.abs() <= EPS_PLANE_RESIDUAL * scale
                && ((first / first_radius).powi(2) + (second / second_radius).powi(2) - 1.0).abs()
                    <= EPS_PLANE_RESIDUAL
        })
    };
    let direct = mapping_is_valid(radii[0], radii[1]);
    let swapped = mapping_is_valid(radii[1], radii[0]);
    let equal_radii =
        (radii[0] - radii[1]).abs() <= EPS_EQUAL_RADII_RELATIVE * radii[0].max(radii[1]);
    let (first_radius, second_radius) = if direct && (!swapped || equal_radii) {
        (radii[0], radii[1])
    } else if swapped && !direct {
        (radii[1], radii[0])
    } else {
        return None;
    };
    let mut major_direction = if first_radius >= second_radius {
        first_frame_unit
    } else {
        second_frame_unit
    };
    let orientation = endpoints
        .iter()
        .map(|endpoint| {
            dot(
                std::array::from_fn(|index| endpoint[index] - center[index]),
                (*major_direction.as_raw()).into(),
            )
        })
        .find(|projection| projection.abs() > EPS_ORIENTATION_NONZERO * scale);
    if orientation.is_some_and(f64::is_sign_negative) {
        major_direction = major_direction.reversed();
    }
    ellipse(major_direction)
}

fn coordinate_with(
    data: &[u8],
    offset: usize,
    decode: impl Fn(&[u8], usize) -> Option<(f64, usize)>,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x18) {
        let next = offset.checked_add(1)?;
        if decode(data, next).is_some() {
            return Some((0.0, next));
        }
    }
    decode(data, offset)
}

fn coordinate(data: &[u8], offset: usize, cache: &ScalarCache) -> Option<(f64, usize)> {
    coordinate_with(data, offset, |data, pos| {
        scalar::decode_model_reference_coordinate(data, pos, cache)
    })
}

pub(crate) fn arc_z_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    // Arc rows use the first-coordinate lane for every stored coordinate.
    // Its overlapping prefixes have different mappings in the model-reference
    // lane, so that lane is only a fallback for tokens with no arc form.
    coordinate_with(data, offset, |data, pos| {
        scalar::decode_tabulated_cylinder_first_coordinate(data, pos, cache)
            .or_else(|| scalar::decode_model_reference_coordinate(data, pos, cache))
    })
}

fn scalar_suffix<const COUNT: usize>(row: &[u8], cache: &ScalarCache) -> Option<[f64; COUNT]> {
    let mut candidate = None;
    for start in 0..row.len() {
        let Some(values) = (|| {
            let mut cursor = crate::psb::Cursor::at(row, start);
            let mut values = [0.0; COUNT];
            for value in &mut values {
                *value = cursor.take_with(|data, pos| coordinate(data, pos, cache))?;
            }
            (cursor.pos() == row.len() && values.iter().all(|value| value.is_finite()))
                .then_some(values)
        })() else {
            continue;
        };
        if candidate.is_some() {
            return None;
        }
        candidate = Some(values);
    }
    candidate
}

const CONIC_FIELD_HEADERS: [&[u8]; 10] = [
    b"\xe0\x01id\0",
    b"\xe0\x01type\0",
    b"\xe0\x01flip\0",
    b"\xe0\x02end1\0",
    b"\xe0\x02end2\0",
    b"\xe0\x02t0\0",
    b"\xe0\x02t1\0",
    b"\xe0\x02c1\0",
    b"\xe0\x02c2\0",
    b"\xe0\x02local_sys\0",
];

fn next_conic_field(block: &[u8], start: usize) -> Option<(usize, usize)> {
    CONIC_FIELD_HEADERS
        .iter()
        .enumerate()
        .filter_map(|(field, header)| {
            find_in(block, header, start, block.len()).map(|offset| (offset, field))
        })
        .min_by_key(|(offset, _)| *offset)
}

/// The offset of the value of `field`, when it is the next field from `start`.
fn conic_field(block: &[u8], start: usize, field: usize) -> Option<usize> {
    let (offset, next) = next_conic_field(block, start)?;
    if next == field {
        offset.checked_add(CONIC_FIELD_HEADERS[field].len())
    } else {
        None
    }
}

fn conic_point_at(
    data: &[u8],
    array_open: usize,
    cache: &ScalarCache,
) -> Option<(FinitePoint3, usize)> {
    (data.get(array_open) == Some(&crate::psb::token::ARRAY_OPEN)).then_some(())?;
    let (count, after_count) = crate::psb::compact_int(data, array_open.checked_add(1)?)?;
    (count == 3).then_some(())?;
    let mut cursor = crate::psb::Cursor::at(data, after_count);
    let mut values = [0.0; 3];
    for value in &mut values {
        *value = cursor.take_with(|data, pos| coordinate(data, pos, cache))?;
    }
    Some((FinitePoint3::new(values.into())?, cursor.pos()))
}

struct ConicFrameRun {
    slots: [f64; 3],
    len: usize,
}

impl ConicFrameRun {
    fn triple(slots: [f64; 3]) -> Self {
        Self { slots, len: 3 }
    }

    fn single(value: f64) -> Self {
        Self {
            slots: [value, 0.0, 0.0],
            len: 1,
        }
    }

    fn as_slice(&self) -> &[f64] {
        &self.slots[..self.len]
    }
}

fn conic_frame_run(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(ConicFrameRun, usize)> {
    let frame_coordinate = |off| {
        scalar::decode_model_reference_coordinate(data, off, cache)
            .or_else(|| scalar::decode_tabulated_cylinder_frame_coordinate(data, off, cache))
    };
    let next = offset.checked_add(1)?;
    if let Some(pair_end) = offset
        .checked_add(2)
        .filter(|&pair_end| data.get(offset..pair_end) == Some(&[0x18, 0xe5]))
    {
        return Some((ConicFrameRun::triple([0.0, 1.0, 0.0]), pair_end));
    }
    if data.get(offset) == Some(&0x18) && next == data.len() {
        return Some((ConicFrameRun::single(0.0), next));
    }
    if data.get(offset) == Some(&0x18) && frame_coordinate(next).is_some() {
        return Some((ConicFrameRun::single(0.0), next));
    }
    let (value, next) = frame_coordinate(offset)?;
    Some((ConicFrameRun::single(value), next))
}

fn conic_local_system(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<cadmpeg_ir::scalar::FiniteVector<12>> {
    if let Some(slots) = scalar::decode_explicit_local_system_slots(body, cache) {
        return Some(slots);
    }
    let mut values = [0.0; 12];
    let mut count = 0;
    let mut cursor = crate::psb::Cursor::new(body);
    while cursor.pos() < body.len() && count < values.len() {
        let run = cursor.take_with(|data, pos| conic_frame_run(data, pos, cache))?;
        let end = count.checked_add(run.as_slice().len())?;
        values.get_mut(count..end)?.copy_from_slice(run.as_slice());
        count = end;
    }
    if cursor.pos() != body.len() || count != values.len() {
        return None;
    }
    cadmpeg_ir::scalar::FiniteVector::new(values)
}

fn named_conic_local_system(
    data: &[u8],
    start: usize,
    cache: &ScalarCache,
) -> Option<(usize, Option<cadmpeg_ir::scalar::FiniteVector<12>>)> {
    const TERMINATOR: &[u8] = &[0xf2, crate::psb::token::ENTITY_REF];
    // resource-cap: MAX_FRAME_BYTES = 1
    const MAX_FRAME_BYTES: usize = 12 * 9;
    let mut marker_count = 0_usize;
    let mut only_marker = 0_usize;
    let mut complete_frame = None;
    let mut competing_frame = false;
    for candidate in start..data.len() {
        if candidate
            .checked_add(TERMINATOR.len())
            .and_then(|end| data.get(candidate..end))
            != Some(TERMINATOR)
        {
            continue;
        }
        marker_count = marker_count.checked_add(1)?;
        only_marker = candidate;
        if candidate
            .checked_sub(start)
            .is_some_and(|len| len <= MAX_FRAME_BYTES)
        {
            if let Some(frame) = conic_local_system(&data[start..candidate], cache) {
                competing_frame |= complete_frame.is_some();
                complete_frame = Some((candidate, frame));
            }
        }
    }
    if !competing_frame {
        if let Some(frame) = complete_frame {
            return Some((frame.0, Some(frame.1)));
        }
    }
    match marker_count {
        0 => Some((data.len(), conic_local_system(&data[start..], cache))),
        1 => Some((
            only_marker,
            conic_local_system(&data[start..only_marker], cache),
        )),
        _ => None,
    }
}

/// Why a row of a reference list gives no entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnreadRow {
    /// The `flip` prefix of a positional ellipse is no complete compact integer.
    EllipseFlipPrefix,
    /// The fields do not read, or they state no entity of the list's kind.
    Fields,
}

fn named_conic(
    block: &[u8],
    id_start: usize,
    offset: usize,
    cache: &ScalarCache,
) -> Option<ReferenceConic> {
    let integer = |field, from| crate::psb::compact_int(block, conic_field(block, from, field)?);
    let real = |field, from| {
        let (value, next) = coordinate(block, conic_field(block, from, field)?, cache)?;
        Some((FiniteReal::new(value)?, next))
    };
    let (entity_id, next) = crate::psb::compact_int(block, id_start)?;
    let (type_id, next) = integer(1, next)?;
    let (flip, next) = integer(2, next)?;
    let (start, next) = conic_point_at(block, conic_field(block, next, 3)?, cache)?;
    let (end, mut next) = conic_point_at(block, conic_field(block, next, 4)?, cache)?;
    let mut parameter_start = None;
    if let Some(at) = conic_field(block, next, 5) {
        (parameter_start, next) = conic_parameter(block, at, None, cache)?;
    }
    let mut parameter_end = None;
    if let Some(at) = conic_field(block, next, 6) {
        (parameter_end, next) = conic_parameter(block, at, parameter_start, cache)?;
    }
    let (coefficient_1, next) = real(7, next)?;
    let (coefficient_2, next) = real(8, next)?;
    let local_opener = conic_field(block, next, 9)?;
    let local_start = local_opener.checked_add(crate::psb::token::LOCAL_SYSTEM_PREFIX.len())?;
    (block.get(local_opener..local_start) == Some(&crate::psb::token::LOCAL_SYSTEM_PREFIX))
        .then_some(())?;
    let (local_end, local_system) = named_conic_local_system(block, local_start, cache)?;
    next_conic_field(block, local_end).is_none().then_some(())?;
    Some(ReferenceConic {
        entity_id,
        type_id: ConicType::from(type_id),
        flip,
        start,
        end,
        parameter_start,
        parameter_end,
        coefficient_1,
        coefficient_2,
        local_system,
        body: block[id_start..local_end].to_vec(),
        offset,
    })
}

/// The conic lists whose first record names its fields.
pub(crate) fn named_conics(payload: &[u8]) -> Vec<Result<ReferenceConic, UnreadRow>> {
    const LIST: &[u8] = b"ent_list(conic)\0";
    const NEXT_LIST: &[u8] = b"\xe0\x00ent_list(";
    let cache = ScalarCache::from_section(payload);
    let mut result = Vec::new();
    let mut search = 0;
    while let Some(offset) = find_in(payload, LIST, search, payload.len()) {
        let Some(fields_start) = offset.checked_add(LIST.len()) else {
            break;
        };
        search = find_in(payload, NEXT_LIST, fields_start, payload.len()).unwrap_or(payload.len());
        let block = &payload[fields_start..search];
        if let Some(id_start) = conic_field(block, 0, 0) {
            result.push(named_conic(block, id_start, offset, &cache).ok_or(UnreadRow::Fields));
        }
    }
    result
}

fn conic_parameter(
    body: &[u8],
    offset: usize,
    opposite_of: Option<FiniteReal>,
    cache: &ScalarCache,
) -> Option<(Option<FiniteReal>, usize)> {
    if body.get(offset) == Some(&0x11) {
        let opposite = match opposite_of {
            Some(value) => Some(FiniteReal::new(value.get() + std::f64::consts::PI)?),
            None => None,
        };
        return Some((opposite, offset.checked_add(1)?));
    }
    let (value, next) = coordinate(body, offset, cache)?;
    Some((Some(FiniteReal::new(value)?), next))
}

fn positional_conic_local_system(
    body: &[u8],
    local_start: usize,
    cache: &ScalarCache,
) -> Option<(usize, cadmpeg_ir::scalar::FiniteVector<12>)> {
    // resource-cap: MAX_FRAME_BYTES = 1
    const MAX_FRAME_BYTES: usize = 12 * 9;
    let first_end = local_start.checked_add(1)?;
    let last_end = local_start.checked_add(MAX_FRAME_BYTES)?.min(body.len());
    let mut candidate = None;
    for end in first_end..=last_end {
        let tail = body.get(end..)?;
        if !(tail.is_empty() || tail.first() == Some(&0xe2)) {
            continue;
        }
        if let Some(frame) = conic_local_system(&body[local_start..end], cache) {
            if candidate.is_some() {
                return None;
            }
            candidate = Some((end, frame));
        }
    }
    candidate
}

const POSITIONAL_CONIC_GENERAL_INFO: &[u8] = &[0x02, 0x48, 0x10, 0x00, 0xeb, 0x10, 0, 0, 0, 0];

fn positional_conic(
    row: &EntityListRow<'_>,
    cache: &ScalarCache,
) -> Result<ReferenceConic, UnreadRow> {
    if !row.body.starts_with(POSITIONAL_CONIC_GENERAL_INFO) {
        return Err(UnreadRow::Fields);
    }
    let type_id = ConicType::from(row.type_id);
    let flip = crate::psb::compact_int(row.body, POSITIONAL_CONIC_GENERAL_INFO.len());
    let Some((flip, fields)) = flip else {
        return Err(match type_id {
            ConicType::Ellipse => UnreadRow::EllipseFlipPrefix,
            ConicType::Other(_) => UnreadRow::Fields,
        });
    };
    positional_conic_fields(row, type_id, flip, fields, cache).ok_or(UnreadRow::Fields)
}

fn positional_conic_fields(
    row: &EntityListRow<'_>,
    type_id: ConicType,
    flip: u32,
    mut cursor: usize,
    cache: &ScalarCache,
) -> Option<ReferenceConic> {
    let body = row.body;
    let mut endpoints = [[0.0; 3]; 2];
    for point in &mut endpoints {
        for value in point {
            let (decoded, next) = coordinate(body, cursor, cache)?;
            *value = decoded;
            cursor = next;
        }
    }
    let (parameter_start, next) = conic_parameter(body, cursor, None, cache)?;
    cursor = next;
    let (parameter_end, next) = conic_parameter(body, cursor, parameter_start, cache)?;
    cursor = next;
    let (coefficient_1, next) = coordinate(body, cursor, cache)?;
    cursor = next;
    let (coefficient_2, local_start) = coordinate(body, cursor, cache)?;
    let (local_end, local_system) = positional_conic_local_system(body, local_start, cache)?;
    let start = FinitePoint3::new(endpoints[0].into())?;
    let end = FinitePoint3::new(endpoints[1].into())?;
    let coefficient_1 = FiniteReal::new(coefficient_1)?;
    let coefficient_2 = FiniteReal::new(coefficient_2)?;
    Some(ReferenceConic {
        entity_id: row.entity_id,
        type_id,
        flip,
        start,
        end,
        parameter_start,
        parameter_end,
        coefficient_1,
        coefficient_2,
        local_system: Some(local_system),
        body: body[..local_end].to_vec(),
        offset: row.offset(),
    })
}

pub(crate) fn positional_conics(payload: &[u8]) -> Vec<Result<ReferenceConic, UnreadRow>> {
    read_entity_list(payload, b"ent_list(conic)\0", positional_conic)
}

pub(crate) fn lines(payload: &[u8]) -> Vec<Result<ReferenceLine, UnreadRow>> {
    const PROTOTYPE: &[u8] = b"ent_list(line)\0";
    const LIST: &[u8] = b"\xe0\x00ent_list(";
    const INSTANCE: &[u8] = b"\xe0\x00entity(line)\0";
    const ENTITY: &[u8] = b"\xe0\x00entity(";
    const ROW_START: &[u8] = b"\xf6\xe2";

    let cache = ScalarCache::from_section(payload);
    let mut result = Vec::new();
    let mut search = 0;
    while let Some(prototype) = cadmpeg_core::bytes::find_from(payload, PROTOTYPE, search) {
        let Some(instance_search) = prototype.checked_add(PROTOTYPE.len()) else {
            break;
        };
        let prototype_end =
            cadmpeg_core::bytes::find_from(payload, LIST, instance_search).unwrap_or(payload.len());
        let Some(instance) =
            cadmpeg_core::bytes::find_in(payload, INSTANCE, instance_search, prototype_end)
        else {
            search = prototype_end.max(instance_search);
            continue;
        };
        let Some(rows_start) = instance.checked_add(INSTANCE.len()) else {
            break;
        };
        let block_end =
            cadmpeg_core::bytes::find_from(payload, ENTITY, rows_start).unwrap_or(payload.len());
        let mut starts = Vec::new();
        let mut cursor = rows_start;
        while let Some(start) = cadmpeg_core::bytes::find_in(payload, ROW_START, cursor, block_end)
        {
            if starts.is_empty()
                || match start.checked_sub(1) {
                    Some(before) => payload.get(before) == Some(&0xe3),
                    None => false,
                }
            {
                starts.push(start);
            }
            let Some(next_cursor) = start.checked_add(ROW_START.len()) else {
                break;
            };
            cursor = next_cursor;
        }
        let mut starts_iter = starts.iter().copied().peekable();
        while let Some(start) = starts_iter.next() {
            let end = match starts_iter.peek().copied() {
                Some(next) => match next.checked_sub(1) {
                    Some(before) => before,
                    None => continue,
                },
                None => block_end,
            };
            let end = match end.checked_sub(1) {
                Some(before) if payload.get(before) == Some(&0xe3) => before,
                Some(_) | None => end,
            };
            if start >= end {
                continue;
            }
            let line = scalar_suffix::<6>(&payload[start..end], &cache).and_then(
                |[first_x, first_y, first_z, last_x, last_y, last_z]| {
                    ReferenceLine::try_new(
                        ReferenceLineKind::Line,
                        FinitePoint3::new([first_x, first_y, first_z].into())?,
                        FinitePoint3::new([last_x, last_y, last_z].into())?,
                        start,
                    )
                },
            );
            result.push(line.ok_or(UnreadRow::Fields));
        }
        search = block_end.max(instance_search);
    }
    result
}

fn line3d_fields(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FinitePoint3, FinitePoint3, PositiveReal)> {
    let candidates = (0..body.len()).filter_map(|start| {
        let mut cursor = start;
        let mut values = [0.0; 7];
        for slot in &mut values {
            let (value, next) = coordinate(body, cursor, cache)?;
            *slot = value;
            cursor = next;
        }
        let first = [values[0], values[1], values[2]];
        let second = [values[3], values[4], values[5]];
        let stored_length = PositiveReal::new(values[6].abs())?;
        let first_checked = FinitePoint3::new(first.into())?;
        let second_checked = FinitePoint3::new(second.into())?;
        ReferenceLine::try_new(
            ReferenceLineKind::Line3d {
                entity_id: 0,
                original_length: stored_length,
            },
            first_checked,
            second_checked,
            0,
        )?;
        Some((start, first_checked, second_checked, stored_length))
    });
    let mut candidates = candidates;
    let (_, first, second, stored_length) = candidates.next()?;
    candidates.next().is_none().then_some(())?;
    Some((first, second, stored_length))
}

struct EntityListRow<'a> {
    offset: usize,
    entity_id: u32,
    type_id: u32,
    body: &'a [u8],
}

impl EntityListRow<'_> {
    fn offset(&self) -> usize {
        self.offset
    }
}

/// Read every positional row of `list`, in stored order.
fn read_entity_list<T>(
    payload: &[u8],
    list: &[u8],
    read: impl Fn(&EntityListRow<'_>, &ScalarCache) -> Result<T, UnreadRow>,
) -> Vec<Result<T, UnreadRow>> {
    let cache = ScalarCache::from_section(payload);
    entity_list_rows(payload, list)
        .iter()
        .map(|row| read(row, &cache))
        .collect()
}

fn entity_list_rows<'a>(payload: &'a [u8], list: &[u8]) -> Vec<EntityListRow<'a>> {
    const NEXT_LIST: &[u8] = b"\xe0\x00ent_list(";
    let mut rows = Vec::new();
    let mut search = 0;
    while let Some(prototype) = find_in(payload, list, search, payload.len()) {
        let Some(rows_start) = prototype.checked_add(list.len()) else {
            break;
        };
        let block_end =
            find_in(payload, NEXT_LIST, rows_start, payload.len()).unwrap_or(payload.len());
        let mut headers = Vec::new();
        for close in rows_start..block_end {
            if payload.get(close) != Some(&0xe3) {
                continue;
            }
            let Some(row_offset) = close.checked_add(1) else {
                continue;
            };
            let Ok((entity_id, after_id)) = crate::psb::reference_id(payload, row_offset) else {
                continue;
            };
            if !matching_row_id(payload, close, entity_id) {
                continue;
            }
            let Some((type_id, after_type)) = crate::psb::compact_int(payload, after_id) else {
                continue;
            };
            if payload.get(after_type) != Some(&0xe2) {
                continue;
            }
            let Some(body_start) = after_type.checked_add(1) else {
                continue;
            };
            headers.push((close, row_offset, entity_id, type_id, body_start));
        }
        let mut headers_iter = headers.into_iter().peekable();
        while let Some((_, offset, entity_id, type_id, body_start)) = headers_iter.next() {
            let body_end = headers_iter
                .peek()
                .map_or(block_end, |&(next_close, _, _, _, _)| next_close);
            rows.push(EntityListRow {
                offset,
                entity_id,
                type_id,
                body: &payload[body_start..body_end],
            });
        }
        search = block_end;
    }
    rows
}

fn matching_row_id(payload: &[u8], close: usize, id: u32) -> bool {
    let Some(prefix) = payload.get(..close) else {
        return false;
    };
    prefix
        .iter()
        .enumerate()
        .rev()
        .take(8)
        .any(|(candidate, _)| {
            let Ok((previous, after)) = crate::psb::reference_id(payload, candidate) else {
                return false;
            };
            if previous != id {
                return false;
            }
            after == close
                || crate::psb::entity_ref(payload, after)
                    .is_some_and(|(_, reference_end)| reference_end == close)
        })
}

pub(crate) fn line3d_lines(payload: &[u8]) -> Vec<Result<ReferenceLine, UnreadRow>> {
    read_entity_list(payload, b"ent_list(line3d)\0", |row, cache| {
        line3d_fields(row.body, cache)
            .and_then(|(start, end, original_length)| {
                let kind = ReferenceLineKind::Line3d {
                    entity_id: row.entity_id,
                    original_length,
                };
                ReferenceLine::try_new(kind, start, end, row.offset())
            })
            .ok_or(UnreadRow::Fields)
    })
}

fn arc_z_fields(body: &[u8], cache: &ScalarCache, entity_id: u32) -> Option<ReferenceCircle> {
    fn scalar_run<const COUNT: usize>(
        body: &[u8],
        start: usize,
        cache: &ScalarCache,
    ) -> Option<[f64; COUNT]> {
        let mut cursor = start;
        let mut values = [0.0; COUNT];
        for slot in &mut values {
            let (value, next) = arc_z_coordinate(body, cursor, cache)?;
            *slot = value;
            cursor = next;
        }
        Some(values)
    }
    let explicit_axis =
        |center: FinitePoint3, radius: PositiveLength, first: [f64; 3], second: [f64; 3]| {
            let radius = radius.get();
            let center: [f64; 3] = center.get().into();
            let first_delta = std::array::from_fn::<_, 3, _>(|axis| first[axis] - center[axis]);
            let second_delta = std::array::from_fn::<_, 3, _>(|axis| second[axis] - center[axis]);
            let first_distance = first_delta
                .iter()
                .fold(0.0_f64, |norm, value| norm.hypot(*value));
            let second_distance = second_delta
                .iter()
                .fold(0.0_f64, |norm, value| norm.hypot(*value));
            let scale = radius.max(first_distance).max(second_distance).max(1.0);
            let normal = [
                first_delta[1] * second_delta[2] - first_delta[2] * second_delta[1],
                first_delta[2] * second_delta[0] - first_delta[0] * second_delta[2],
                first_delta[0] * second_delta[1] - first_delta[1] * second_delta[0],
            ];
            let normal_length = normal
                .iter()
                .fold(0.0_f64, |norm, value| norm.hypot(*value));
            (first_distance.is_finite()
                && second_distance.is_finite()
                && (first_distance - radius).abs() <= EPS_RADIUS_AGREEMENT * scale
                && (second_distance - radius).abs() <= EPS_RADIUS_AGREEMENT * scale
                && normal_length.is_finite()
                && normal_length > EPS_CIRCLE_NORMAL_NONZERO * scale * scale)
                .then_some(())
                .and_then(|()| {
                    let first = FinitePoint3::new(first.into())?;
                    let second = FinitePoint3::new(second.into())?;
                    let (direction, _) =
                        UnitVector3::normalized_with_length(Vector3::from(normal))?;
                    Some((direction, first, second))
                })
        };
    let explicit = (0..body.len()).filter_map(|start| {
        let values = scalar_run::<10>(body, start, cache)?;
        let center = [values[0], values[1], values[2]];
        let radius = PositiveLength::new(values[3].abs())?;
        let first = [values[4], values[5], values[6]];
        let second = [values[7], values[8], values[9]];
        let center = FinitePoint3::new(center.into())?;
        let (axis, first, second) = explicit_axis(center, radius, first, second)?;
        ReferenceCircle::try_new(
            entity_id,
            crate::reference::ReferenceCircleCenter::Stored(center),
            radius,
            axis,
            [first, second],
            start,
        )
    });
    let diametric = (0..body.len()).filter_map(|start| {
        let values = scalar_run::<7>(body, start, cache)?;
        let radius = PositiveLength::new(values[0].abs())?;
        let first = [values[1], values[2], values[3]];
        let second = [values[4], values[5], values[6]];
        let first = FinitePoint3::new(first.into())?;
        let second = FinitePoint3::new(second.into())?;
        ReferenceCircle::try_new(
            entity_id,
            crate::reference::ReferenceCircleCenter::Diameter,
            radius,
            UnitVector3::Z_AXIS,
            [first, second],
            start,
        )
    });
    let mut candidates = explicit.chain(diametric);
    let circle = candidates.next()?;
    candidates.next().is_none().then_some(circle)
}

pub(crate) fn arc_z_circles(payload: &[u8]) -> Vec<Result<ReferenceCircle, UnreadRow>> {
    read_entity_list(payload, b"ent_list(arc_z)\0", |row, cache| {
        let mut circle = arc_z_fields(row.body, cache, row.entity_id).ok_or(UnreadRow::Fields)?;
        circle.offset = row.offset();
        Ok(circle)
    })
}

#[cfg(test)]
mod tests;
