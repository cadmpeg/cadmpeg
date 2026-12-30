// SPDX-License-Identifier: Apache-2.0
//! Per-layout readers for positional cylinder frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::PositiveLength;

use super::{
    type24_round_edge_separator_end, type24_round_edge_shell_end, PositionalCylinderFrame,
    EPS_CYLINDER_GEOMETRY_MIN, EPS_CYLINDER_GEOMETRY_RELATIVE, EPS_SUPPORT_ORTHOGONALITY,
    EPS_SURFACE_AGREEMENT, EPS_SURFACE_NONZERO,
};
use crate::psb;
use crate::scalar;
use crate::vecmath::local_system_lanes;

pub(crate) mod complete_rows;

#[derive(Clone, Copy)]
pub(crate) enum CylinderRotationFrame {
    Admitted(PositionalCylinderFrame),
    CompleteRow(PositionalCylinderFrame),
    Unresolved,
}

impl CylinderRotationFrame {
    pub(super) fn from_frame(frame: Option<PositionalCylinderFrame>) -> Self {
        frame.map_or(Self::Unresolved, Self::Admitted)
    }

    pub(super) fn is_complete_row(self) -> bool {
        matches!(self, Self::CompleteRow(_))
    }

    pub(crate) fn frame(self) -> Option<PositionalCylinderFrame> {
        match self {
            Self::Admitted(frame) | Self::CompleteRow(frame) => Some(frame),
            Self::Unresolved => None,
        }
    }
}

pub(crate) fn bounded_rotation_envelope(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<([f64; 4], [f64; 6], usize)> {
    let mut values = [0.0; 10];
    let mut slot = 0usize;
    let mut cursor = 0usize;
    while slot < 4 {
        let previous = slot.checked_sub(1).map(|i| values[i]);
        let parameter = (slot == 0 || slot == 2)
            .then(|| scalar::revolution_frames::parameter_literal(body, cursor))
            .flatten()
            .map(|(value, end)| (value, 1, end));
        let (value, repeat, end) = parameter.or_else(|| {
            scalar::decode_stateful_scalar_run(
                body,
                cursor,
                previous,
                cache,
                scalar::StatefulScalarKind::CylinderRotation,
            )
        })?;
        let next = slot.checked_add(repeat)?;
        values.get_mut(slot..next)?.fill(value);
        slot = next;
        cursor = end;
    }
    (super::angular_interval_valid([values[0], values[2]]) && values[3] > values[1])
        .then_some(())?;
    scalar::fill_scalar_runs(&mut values, &mut slot, &mut cursor, 10, |offset, prev| {
        scalar::decode_stateful_scalar_run(
            body,
            offset,
            prev,
            cache,
            scalar::StatefulScalarKind::CylinderRotation,
        )
    })?;
    cursor = psb::skip_entity_ref(body, cursor)?;
    let bounds = [values[0], values[1], values[2], values[3]];
    let corners = [
        values[4], values[5], values[6], values[7], values[8], values[9],
    ];
    Some((bounds, corners, cursor))
}

pub(crate) fn bounded_rotation_cylinder_frame(
    bounds: [f64; 4],
    corners: [f64; 6],
    slots: cadmpeg_ir::scalar::FiniteVector<12>,
    radius: f64,
) -> Option<PositionalCylinderFrame> {
    (super::angular_interval_valid([bounds[0], bounds[2]]) && bounds[3] > bounds[1])
        .then_some(())?;
    let [.., origin] = local_system_lanes(slots.get());
    let (reference, axis) = scalar::rotation_plane_axes(slots.as_raw())?;
    let axis_index = exact_coordinate_axis(axis)?;
    let mut frame =
        PositionalCylinderFrame::new(origin, axis, reference, radius, Some(bounds[3] - bounds[1]))?;
    let bounds = [[bounds[0], bounds[2]], [bounds[1], bounds[3]]];
    let corners_2 = [
        [corners[0], corners[1], corners[2]],
        [corners[3], corners[4], corners[5]],
    ];
    let axes = frame.patch_box_intervals(bounds, corners_2)?;
    axes.into_iter()
        .enumerate()
        .all(|(i, [stored, computed])| {
            if i == axis_index {
                return super::inline_close(stored[0], computed[0])
                    && super::inline_close(stored[1], computed[1]);
            }
            let tol = EPS_SURFACE_AGREEMENT * origin[i].abs().max(radius).max(1.0);
            stored[0] >= origin[i] - radius - tol
                && stored[1] <= origin[i] + radius + tol
                && stored[0] <= computed[0] + tol
                && stored[1] >= computed[1] - tol
        })
        .then_some(())?;
    frame.parameter_bounds = Some(bounds);
    Some(frame)
}

fn exact_coordinate_axis(axis: [f64; 3]) -> Option<usize> {
    let index = axis
        .iter()
        .position(|value| (value.abs() - 1.0).abs() <= EPS_SURFACE_AGREEMENT)?;
    axis.iter()
        .enumerate()
        .all(|(i, value)| i == index || value.abs() <= EPS_SURFACE_AGREEMENT)
        .then_some(index)
}

pub(crate) fn bounded_rotation_parameter_bounds(
    body: &[u8],
    frame: PositionalCylinderFrame,
    cache: &scalar::ScalarCache,
) -> Option<[[f64; 2]; 2]> {
    let (bounds, corners, end) = bounded_rotation_envelope(body, cache)?;
    (end == body.len()
        || body.get(end) == Some(&psb::token::COMPOUND_CLOSE)
        || super::starts_with_cylinder_prototype(body, end))
    .then_some(())?;
    let u = frame.frame().ref_direction();
    let n = frame.frame().axis();
    let v = crate::vecmath::cross(n, u);
    let o = frame.frame().origin();
    let slots = cadmpeg_ir::scalar::FiniteVector::new([
        u[0], v[0], n[0], u[1], v[1], n[1], u[2], v[2], n[2], o[0], o[1], o[2],
    ])?;
    bounded_rotation_cylinder_frame(bounds, corners, slots, frame.radius().get())?;
    Some([[bounds[0], bounds[2]], [bounds[1], bounds[3]]])
}

pub(crate) fn counted_rotation_parameter_bounds(
    payload: &[u8],
    rows: &[(super::SurfaceRow, usize)],
    cache: &scalar::ScalarCache,
    identity: (u32, u32, usize),
    frame: PositionalCylinderFrame,
) -> Option<[[f64; 2]; 2]> {
    let (id, owner, offset) = identity;
    let (index, (row, frame_end)) =
        cadmpeg_core::decode::exactly_one(rows.iter().enumerate().filter(|(_, (row, _))| {
            row.id == id
                && row.feature_id == owner
                && row.offset == offset
                && row.kind == super::SurfaceKind::Cylinder
        }))?;
    let end = index
        .checked_add(1_usize)
        .and_then(|next| rows.get(next))
        .map_or(*frame_end, |(next, _)| next.offset.min(*frame_end));
    let start = super::row_prefix::positional_body_start(payload, row)?;
    bounded_rotation_parameter_bounds(payload.get(start..end)?, frame, cache)
}

fn rotation_cylinder_body_prefix(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(CylinderRotationFrame, usize)> {
    let (bounds, corners, end) = bounded_rotation_envelope(body, cache)?;
    let mut view = cadmpeg_core::decode::View::over_retained(body);
    view.seek(end)?;
    (view.u8()? == psb::token::COMPOUND_CLOSE).then_some(())?;
    let local_start = view.read_len();
    let (slots, count) = scalar::decode_cylinder_rotation_prefix(body.get(local_start..)?, cache)?;
    view.seek(local_start.checked_add(count)?)?;
    let (radius, end) = scalar::decode_inline_surface_suffix_scalar(body, view.read_len(), cache)?;
    view.seek(end)?;
    Some((
        CylinderRotationFrame::from_frame(bounded_rotation_cylinder_frame(
            bounds, corners, slots, radius,
        )),
        view.read_len(),
    ))
}

fn compact_cylinder_frame_scalar(
    head: u8,
    view: &mut cadmpeg_core::decode::View<'_>,
) -> Option<f64> {
    if head == 0x0d {
        return scalar::named_constant(0x0d);
    }
    scalar::frame_scalar(head, view)
}

fn compact_cylinder_frame_scalars<const N: usize>(
    body: &[u8],
    start: usize,
    require_grouped: bool,
) -> Option<(cadmpeg_ir::scalar::FiniteVector<N>, usize)> {
    let mut view = cadmpeg_core::decode::View::over_retained(body);
    view.seek(start)?;
    let mut slots = [0.0_f64; N];
    let mut filled = 0_usize;
    let mut saw_grouped = false;
    while filled < N {
        let head = view.u8()?;
        if let 0xe4..=0xe6 = head {
            let previous = *slots.get(filled.checked_sub(1)?)?;
            let count = usize::from(head.checked_sub(0xe3)?);
            let next = filled.checked_add(count)?;
            slots.get_mut(filled..next)?.fill(previous);
            filled = next;
        } else {
            saw_grouped |= matches!(head, 0x19..=0x4a);
            *slots.get_mut(filled)? = compact_cylinder_frame_scalar(head, &mut view)?;
            filled = filled.checked_add(1)?;
        }
    }
    (!require_grouped || saw_grouped).then_some(())?;
    Some((
        cadmpeg_ir::scalar::FiniteVector::new(slots)?,
        view.read_len(),
    ))
}

fn frame_scalar_rotation_cylinder_body_prefix(
    body: &[u8],
) -> Option<(CylinderRotationFrame, usize)> {
    let (envelope, end) = compact_cylinder_frame_scalars::<10>(body, 0, true)?;
    let mut view = cadmpeg_core::decode::View::over_retained(body);
    view.seek(end)?;
    (view.u8()? == psb::token::COMPOUND_CLOSE).then_some(())?;
    let (slots, after_frame) = compact_cylinder_frame_scalars::<12>(body, view.read_len(), false)?;
    view.seek(after_frame)?;
    let head = view.u8()?;
    let radius = compact_cylinder_frame_scalar(head, &mut view)?;
    let values = envelope.get();
    let bounds = [values[0], values[1], values[2], values[3]];
    let corners = [
        values[4], values[5], values[6], values[7], values[8], values[9],
    ];
    Some((
        CylinderRotationFrame::from_frame(bounded_rotation_cylinder_frame(
            bounds, corners, slots, radius,
        )),
        view.read_len(),
    ))
}

pub(super) fn compact_rotation_cylinder_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<super::InlineSurfaceBody> {
    let (frame, terminal_close) = rotation_cylinder_body_prefix(body, cache)
        .or_else(|| frame_scalar_rotation_cylinder_body_prefix(body))?;
    let mut view = cadmpeg_core::decode::View::over_retained(body);
    view.seek(terminal_close)?;
    (view.u8()? == psb::token::COMPOUND_CLOSE).then_some(())?;
    Some(super::InlineSurfaceBody {
        terminal_close: Some(terminal_close),
        type26_minor_radius: super::InlineType26MinorRadius::Absent,
        withheld_cone_origin_start: None,
        matrix_frame: true,
        rotation_frame: false,
        ruled: None,
        carrier: frame
            .frame()
            .map(|frame| super::InlineSurfaceCarrier::Cylinder {
                frame,
                split_bounds: None,
            }),
        rotation_cylinder: false,
    })
}

pub(crate) fn named_rotation_cylinder_frame(
    row: &super::SurfaceRow,
    parameter: &super::SurfaceParameterRecord,
    rows: &[super::SurfaceRow],
    prototypes: &[crate::surface::SurfacePrototypeRecord],
    frames: &[std::ops::Range<usize>],
    cache: &scalar::ScalarCache,
) -> Option<CylinderRotationFrame> {
    let (frame, own) = super::row_spans(row, rows, frames)?;
    let mut candidates = super::cylinder_prototypes_in(prototypes, own).peekable();
    if candidates.peek().is_some() {
        let prototype = cadmpeg_core::decode::exactly_one(candidates)?;
        return named_rotation_cylinder_parameter_frame(parameter, prototype, cache);
    }
    let prototype = cadmpeg_core::decode::exactly_one(super::cylinder_prototypes_in(
        prototypes,
        frame.start..row.offset,
    ))?;
    let (_, complete, _) = named_rotation_cylinder_slots(prototype, cache)?;
    complete.then_some(())?;
    named_cylinder_radius(prototype)?;
    let (frame, end) = rotation_cylinder_body_prefix(&parameter.body, cache)?;
    (end == parameter.body.len() && parameter.boundary == super::SurfaceBodyBoundary::CompoundClose)
        .then_some(frame)
}

pub(crate) fn named_rotation_cylinder_parameter_frame(
    parameter: &super::SurfaceParameterRecord,
    prototype: &super::SurfacePrototypeRecord,
    cache: &scalar::ScalarCache,
) -> Option<CylinderRotationFrame> {
    if let Some(frame) = complete_rows::prototype_frame(parameter, prototype) {
        return Some(CylinderRotationFrame::CompleteRow(frame));
    }
    let (slots, complete, floating) = named_rotation_cylinder_slots(prototype, cache)?;
    if complete {
        if let Some(frame) =
            super::bends::named_frame(parameter, slots, named_cylinder_radius(prototype), cache)
        {
            return Some(frame);
        }
    }
    let envelope = bounded_rotation_envelope(&parameter.body, cache)
        .filter(|(_, _, end)| *end == parameter.body.len());
    let Some((bounds, corners, _)) = envelope else {
        return floating.then_some(CylinderRotationFrame::Unresolved);
    };
    Some(CylinderRotationFrame::from_frame((|| {
        complete.then_some(())?;
        bounded_rotation_cylinder_frame(bounds, corners, slots, named_cylinder_radius(prototype)?)
    })()))
}

fn named_rotation_cylinder_slots(
    prototype: &super::SurfacePrototypeRecord,
    cache: &scalar::ScalarCache,
) -> Option<(cadmpeg_ir::scalar::FiniteVector<12>, bool, bool)> {
    let field = prototype.field("local_sys")?;
    let body = field.body.strip_prefix(&psb::token::LOCAL_SYSTEM_PREFIX)?;
    let (slots, end) = scalar::decode_cylinder_rotation_prefix(body, cache)?;
    let mut cursor = 0;
    let mut previous = None;
    let mut floating = false;
    while cursor < end {
        floating |= matches!(body.get(cursor), Some(0x19 | 0x32));
        let (value, _, next) = scalar::decode_stateful_scalar_run(
            body,
            cursor,
            previous,
            cache,
            scalar::StatefulScalarKind::CylinderRotation,
        )?;
        previous = Some(value);
        cursor = next;
    }
    Some((
        slots,
        end == body.len() || body.get(end..) == Some(&[0xe1]),
        floating,
    ))
}

fn named_cylinder_radius(prototype: &super::SurfacePrototypeRecord) -> Option<f64> {
    let super::SurfaceNamedValue::ScalarSequence(radii) = &prototype.field("radius")?.value else {
        return None;
    };
    let [radius] = radii.as_slice() else {
        return None;
    };
    (radius.is_finite() && *radius > 0.0).then_some(*radius)
}

const CYLINDER_11_18_13_PREFIX: [u8; 3] = [0x11, 0x18, 0x13];

pub(super) enum PositionalCylinderRead {
    Resolved(PositionalCylinderFrame),
    Ambiguous,
    Unresolved,
}

pub(super) fn decode_positional_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> PositionalCylinderRead {
    let fixed_prefix_candidates = body
        .strip_prefix(&CYLINDER_11_18_13_PREFIX)
        .map(|rest| {
            [
                decode_local_system_cylinder_frame(rest, cache),
                decode_zero_support_cylinder_frame(rest, cache),
                decode_referenced_planar_envelope_cylinder_frame(rest, cache),
                decode_held_axis_cylinder_frame_body(rest, cache),
                decode_axial_radial_cylinder_frame(rest, cache),
                decode_seven_scalar_axis_aligned_cylinder(
                    rest,
                    cache,
                    scalar::decode_in_surface_row_lane,
                    false,
                    true,
                ),
                decode_seven_scalar_axis_aligned_cylinder(
                    rest,
                    cache,
                    scalar::decode_tabulated_cylinder_first_coordinate,
                    true,
                    false,
                ),
            ]
        })
        .into_iter()
        .flatten()
        .flatten();
    let other_candidates = [
        decode_compact_y_axis_cylinder_frame(body, cache),
        decode_complete_directrix_interval_cylinder_frame(body, cache),
        decode_selector_corner_interval_cylinder_frame(body, cache),
        decode_signed_zero_support_cylinder_frame(body, cache),
        decode_signed_axis_aligned_cylinder_frame(body, cache),
        decode_signed_axial_radial_cylinder_frame(body, cache),
        decode_signed_radial_envelope_cylinder_frame(body, cache),
        decode_xz_axis_y_radial_cylinder_frame(body, cache),
        decode_symmetric_revolution_cylinder_frame(body, cache),
        decode_axial_endpoint_radial_sample_cylinder_frame(body, cache),
        decode_precise_center_edge_cylinder_frame(body, cache),
        decode_precise_held_center_cylinder_frame(body, cache),
        decode_compound_local_system_cylinder_frame(body, cache),
        decode_local_system_suffix_cylinder_frame(body, cache),
    ]
    .into_iter()
    .flatten();
    let mut matched = fixed_prefix_candidates.chain(other_candidates);
    if let Some(first) = matched.next() {
        return if matched.all(|candidate| positional_cylinder_frames_agree(first, candidate)) {
            PositionalCylinderRead::Resolved(first)
        } else {
            PositionalCylinderRead::Ambiguous
        };
    }
    match decode_positional_orthonormal_cylinder_frame(body, cache) {
        Some(frame) => PositionalCylinderRead::Resolved(frame),
        None => PositionalCylinderRead::Unresolved,
    }
}

fn decode_positional_orthonormal_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    super::unique_complete_frame(body, positional_orthonormal_cylinder_frames(body, cache))
}

pub(super) fn first_closed_orthonormal_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalCylinderFrame, usize)> {
    super::first_closed_frame(body, positional_orthonormal_cylinder_frames(body, cache))
}

fn positional_orthonormal_cylinder_frames<'a>(
    body: &'a [u8],
    cache: &'a scalar::ScalarCache,
) -> impl Iterator<Item = (PositionalCylinderFrame, usize)> + 'a {
    super::frames_after_closes(body, |start| {
        decode_positional_orthonormal_cylinder_after_envelope(body, start, cache)
    })
}

fn decode_positional_orthonormal_cylinder_after_envelope(
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
) -> Option<(PositionalCylinderFrame, usize)> {
    let ((origin, stored_axis, ref_direction), [radius], end) =
        super::decode_orthonormal_frame_with_radii::<1>(body, local_start, cache, false)?;
    let frame = PositionalCylinderFrame::new(origin, stored_axis, ref_direction, radius, None)?;
    Some((frame, end))
}

pub(super) fn decode_selector_corner_interval_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let selector = |offset: usize| match body.get(offset..) {
        Some([value @ 0x11..=0x14, ..]) => Some((*value, offset.checked_add(1_usize)?)),
        Some([0x00, value @ 0x11, 0x13, ..] | [0x00, value @ 0x13, 0x1a, ..]) => {
            Some((*value, offset.checked_add(3_usize)?))
        }
        _ => None,
    };
    let (first_selector, first_parameter_start) = selector(0)?;
    let (first_parameter, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, first_parameter_start, cache)?;
    let (second_selector, second_parameter_start) = selector(next)?;
    let (second_parameter, mut cursor) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, second_parameter_start, cache)?;
    let mut corners = [[None; 3]; 2];
    for corner in &mut corners {
        for coordinate in corner {
            if matches!(body.get(cursor), Some(0x92 | 0xda)) {
                let next = cursor.checked_add(7_usize)?;
                body.get(cursor..next)?;
                cursor = next;
                continue;
            }
            let (value, next) =
                scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
            value.is_finite().then_some(())?;
            *coordinate = Some(value);
            cursor = next;
        }
    }
    let tail = body.get(cursor..)?;
    (tail.is_empty() || psb::is_entity_reference(tail)).then_some(())?;

    let parameter_span = (second_parameter - first_parameter).abs();
    let mut spans =
        std::array::from_fn::<_, 3, _>(|axis| Some(corners[1][axis]? - corners[0][axis]?));
    let scale = corners
        .iter()
        .flatten()
        .filter_map(|value| *value)
        .chain([first_parameter, second_parameter])
        .map(f64::abs)
        .fold(1.0, f64::max);
    (parameter_span > EPS_CYLINDER_GEOMETRY_MIN * scale).then_some(())?;
    let close =
        |left: f64, right: f64| (left - right).abs() <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale;
    let axis_index = cadmpeg_core::decode::exactly_one(
        (0..3).filter(|axis| spans[*axis].is_some_and(|span| close(span.abs(), parameter_span))),
    )?;
    let [first_radial, second_radial] = match axis_index {
        0 => [1, 2],
        1 => [0, 2],
        2 => [0, 1],
        _ => return None,
    };
    match (spans[first_radial], spans[second_radial]) {
        (Some(first), Some(second)) => close(first.abs(), second.abs()).then_some(())?,
        (Some(known), None) => spans[second_radial] = Some(known),
        (None, Some(known)) => spans[first_radial] = Some(known),
        (None, None) => return None,
    }
    for radial_axis in [first_radial, second_radial] {
        match corners.map(|corner| corner[radial_axis]) {
            [None, Some(second)] => corners[0][radial_axis] = Some(second - spans[radial_axis]?),
            [Some(first), None] => corners[1][radial_axis] = Some(first + spans[radial_axis]?),
            [Some(_), Some(_)] => {}
            [None, None] => return None,
        }
    }
    let complete_corner = |[x, y, z]: [Option<f64>; 3]| Some([x?, y?, z?]);
    let corners = [complete_corner(corners[0])?, complete_corner(corners[1])?];
    let radius = f64::midpoint(spans[first_radial]?.abs(), spans[second_radial]?.abs());
    (radius > EPS_CYLINDER_GEOMETRY_MIN * scale).then_some(())?;

    let (first_axial, second_axial, axis_sign) = axial_origin_and_sign(
        corners,
        axis_index,
        [first_parameter, second_parameter],
        close,
    )?;
    let transverse_maxima = match [first_selector, second_selector] {
        [0x12, 0x11] => [true, true],
        [0x11, 0x14] => [true, false],
        [0x14, 0x13] => [false, false],
        [0x13, 0x12] => [false, true],
        _ => return None,
    };
    cylinder_frame_from_corner_extrema(
        corners,
        (
            axis_index,
            axis_sign,
            f64::midpoint(first_axial, second_axial),
        ),
        ([first_radial, second_radial], transverse_maxima),
        (radius, parameter_span),
    )
}

fn axial_origin_and_sign(
    corners: [[f64; 3]; 2],
    axis_index: usize,
    parameters: [f64; 2],
    close: impl Fn(f64, f64) -> bool,
) -> Option<(f64, f64, f64)> {
    cadmpeg_core::decode::exactly_one(
        [
            (
                corners[0][axis_index] - parameters[0],
                corners[1][axis_index] - parameters[1],
                1.0,
            ),
            (
                corners[0][axis_index] + parameters[0],
                corners[1][axis_index] + parameters[1],
                -1.0,
            ),
        ]
        .into_iter()
        .filter(|(first, second, _)| close(*first, *second)),
    )
}

fn cylinder_frame_from_corner_extrema(
    corners: [[f64; 3]; 2],
    (axis_index, axis_sign, axial_origin): (usize, f64, f64),
    (radial_axes, radial_maxima): ([usize; 2], [bool; 2]),
    (radius, parameter_span): (f64, f64),
) -> Option<PositionalCylinderFrame> {
    let mut origin = [0.0; 3];
    origin[axis_index] = axial_origin;
    for (radial_axis, take_maximum) in radial_axes.into_iter().zip(radial_maxima) {
        origin[radial_axis] = if take_maximum {
            corners[0][radial_axis].max(corners[1][radial_axis])
        } else {
            corners[0][radial_axis].min(corners[1][radial_axis])
        };
    }
    let mut axis = [0.0; 3];
    axis[axis_index] = axis_sign;
    let mut ref_direction = [0.0; 3];
    ref_direction[radial_axes[0]] = 1.0;
    PositionalCylinderFrame::new(origin, axis, ref_direction, radius, Some(parameter_span))
}

pub(super) fn decode_type24_axial_interval_corner_candidates(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<[PositionalCylinderFrame; 4]> {
    let start = type24_round_edge_shell_end(body, cache)?;
    let (first_parameter, mut cursor) = scalar::decode_round_edge_coordinate(body, start, cache)?;
    cursor = type24_round_edge_separator_end(body, cursor, cache)?;
    let (second_parameter, next) = scalar::decode_round_edge_coordinate(body, cursor, cache)?;
    cursor = next;

    let mut corners = [[0.0; 3]; 2];
    for corner in &mut corners {
        for (coordinate_index, coordinate) in corner.iter_mut().enumerate() {
            let (value, next) = if coordinate_index == 0 {
                scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?
            } else {
                scalar::decode_tabulated_cylinder_second_coordinate(body, cursor, cache)?
            };
            value.is_finite().then_some(())?;
            *coordinate = value;
            cursor = next;
        }
    }
    cursor = psb::skip_entity_ref(body, cursor)?;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor = cursor.checked_add(1_usize)?;
    }
    (cursor == body.len()).then_some(())?;

    let parameter_span = (second_parameter - first_parameter).abs();
    let spans = std::array::from_fn::<_, 3, _>(|axis| corners[1][axis] - corners[0][axis]);
    let scale = corners
        .iter()
        .flatten()
        .chain([first_parameter, second_parameter].iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    (parameter_span > EPS_CYLINDER_GEOMETRY_MIN * scale).then_some(())?;
    let close =
        |left: f64, right: f64| (left - right).abs() <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale;
    let axis_index = cadmpeg_core::decode::exactly_one(
        (0..3).filter(|axis| close(spans[*axis].abs(), parameter_span)),
    )?;
    let radial_axes = match axis_index {
        0 => [1, 2],
        1 => [0, 2],
        2 => [0, 1],
        _ => return None,
    };
    let [first_radial, second_radial] = radial_axes;
    close(spans[first_radial].abs(), spans[second_radial].abs()).then_some(())?;
    let radius = f64::midpoint(spans[first_radial].abs(), spans[second_radial].abs());
    (radius > EPS_CYLINDER_GEOMETRY_MIN * scale).then_some(())?;

    let (first_axial, second_axial, axis_sign) = axial_origin_and_sign(
        corners,
        axis_index,
        [first_parameter, second_parameter],
        close,
    )?;
    let axial_origin = f64::midpoint(first_axial, second_axial);
    let frame = |radial_maxima: [bool; 2]| {
        cylinder_frame_from_corner_extrema(
            corners,
            (axis_index, axis_sign, axial_origin),
            (radial_axes, radial_maxima),
            (radius, parameter_span),
        )
    };
    Some([
        frame([true, true])?,
        frame([true, false])?,
        frame([false, false])?,
        frame([false, true])?,
    ])
}

pub(super) fn decode_complete_directrix_interval_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = if body.starts_with(&[0x18, 0xe4, 0x11]) {
        3
    } else if body.starts_with(&[0x18, 0xe4, 0x00, 0x11, 0x07])
        || body.starts_with(&[0x00, 0x11, 0x07, 0x18, 0x13])
    {
        5
    } else {
        return None;
    };
    let mut values = [0.0; 7];
    for value in &mut values {
        let (decoded, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (body.get(cursor..cursor.checked_add(3_usize)?)
        == Some(&[0xf7, 0x17, psb::token::COMPOUND_CLOSE]))
    .then_some(())?;

    let [axial_low, radial_low, transverse_low, signed_length, radial_high, transverse_center, axial_high] =
        values;
    let scale = values.iter().map(|value| value.abs()).fold(1.0, f64::max);
    let close =
        |left: f64, right: f64| (left - right).abs() <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale;
    (signed_length != 0.0).then_some(())?;
    close(axial_high - axial_low, signed_length).then_some(())?;
    let signed_radius = 0.5 * (radial_high - radial_low);
    (signed_radius != 0.0).then_some(())?;
    close(transverse_center - transverse_low, signed_radius.abs()).then_some(())?;

    PositionalCylinderFrame::new(
        [
            f64::midpoint(radial_low, radial_high),
            transverse_center,
            axial_low,
        ],
        [0.0, 0.0, signed_length.signum()],
        [signed_radius.signum(), 0.0, 0.0],
        signed_radius.abs(),
        Some(signed_length.abs()),
    )
}

pub(crate) fn positional_cylinder_frames_agree(
    first: PositionalCylinderFrame,
    second: PositionalCylinderFrame,
) -> bool {
    let scale = first
        .frame()
        .origin()
        .into_iter()
        .chain(second.frame().origin())
        .chain([first.radius.get(), second.radius.get()])
        .chain(first.length.map(PositiveLength::get))
        .chain(second.length.map(PositiveLength::get))
        .map(f64::abs)
        .fold(1.0, f64::max);
    let close =
        |left: f64, right: f64| (left - right).abs() <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale;
    first
        .frame()
        .origin()
        .into_iter()
        .zip(second.frame().origin())
        .all(|(left, right)| close(left, right))
        && first
            .frame()
            .axis()
            .into_iter()
            .zip(second.frame().axis())
            .all(|(left, right)| close(left, right))
        && first
            .frame()
            .ref_direction()
            .into_iter()
            .zip(second.frame().ref_direction())
            .all(|(left, right)| close(left, right))
        && close(first.radius.get(), second.radius.get())
        && match (first.length, second.length) {
            (Some(left), Some(right)) => close(left.get(), right.get()),
            (None, None) => true,
            _ => false,
        }
}

fn decode_xz_axis_y_radial_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    (body.get(..3) == Some(&[0x20, 0x10, 0x00])).then_some(())?;
    let mut values = [0.0; 9];
    let mut cursor = 3_usize;
    for (index, value) in values.iter_mut().enumerate() {
        if index == 5 && body.get(cursor..cursor.checked_add(3_usize)?) == Some(&[0x34, 0xf0, 0x00])
        {
            cursor = cursor.checked_add(3_usize)?;
            continue;
        }
        let (decoded, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (cursor == body.len()).then_some(())?;

    let [first_axial, auxiliary, second_axial, x0, y0, z0, x1, y1, z1] = values;
    let axis_vector = [x1 - x0, 0.0, z1 - z0];
    let length = crate::vecmath::dot(axis_vector, axis_vector).sqrt();
    let radius = 0.5 * (y1 - y0).abs();
    let scale = values
        .into_iter()
        .map(f64::abs)
        .fold(length.max(radius).max(1.0), f64::max);
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    (length.is_finite()
        && length > EPS_SURFACE_NONZERO * scale
        && radius.is_finite()
        && radius > EPS_SURFACE_NONZERO * scale
        && auxiliary.abs() < length
        && close(second_axial - first_axial, z1 - z0))
    .then_some(())?;

    PositionalCylinderFrame::new(
        [x0, f64::midpoint(y0, y1), z0],
        axis_vector.map(|value| value / length),
        [0.0, (y1 - y0).signum(), 0.0],
        radius,
        Some(length),
    )
}

fn decode_axial_endpoint_radial_sample_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let (first_leading, first_end) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, 0, cache)?;
    (first_end == 7 && body.get(first_end) == Some(&0x18)).then_some(())?;
    let (second_leading, second_end) = scalar::decode_tabulated_cylinder_first_coordinate(
        body,
        first_end.checked_add(1_usize)?,
        cache,
    )?;
    (second_end == 15 && body.get(second_end) == Some(&0x0e)).then_some(())?;
    let (radial_x, mut cursor) = scalar::decode_tabulated_cylinder_first_coordinate(
        body,
        second_end.checked_add(1_usize)?,
        cache,
    )?;
    let (axial_start, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let (auxiliary_radial, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    let (radius, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let (axial_end, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let (radial_z, next) = scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    (body.get(next..) == Some(&[0xf7, 0x19])).then_some(())?;

    let values = [
        first_leading,
        second_leading,
        radial_x,
        axial_start,
        auxiliary_radial,
        radius,
        axial_end,
        radial_z,
    ];
    values.into_iter().all(f64::is_finite).then_some(())?;
    let scale = values.into_iter().map(f64::abs).fold(1.0, f64::max);
    let tolerance = EPS_SURFACE_AGREEMENT * scale;
    let length = (axial_end - axial_start).abs();
    (radius > EPS_SURFACE_NONZERO * scale
        && length > EPS_SURFACE_NONZERO * scale
        && radial_x.abs() > EPS_SURFACE_NONZERO * scale
        && auxiliary_radial.abs() <= radius + tolerance
        && (radial_x.hypot(radial_z) - radius).abs() <= EPS_SURFACE_AGREEMENT * radius)
        .then_some(())?;

    PositionalCylinderFrame::new(
        [0.0, axial_start, 0.0],
        [0.0, (axial_end - axial_start).signum(), 0.0],
        [-radial_x.signum(), 0.0, 0.0],
        radius,
        Some(length),
    )
}

fn decode_symmetric_revolution_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = 1;
    let (first_axial, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let separator = match body.first()? {
        0x15 => 0x18,
        0x17 => 0x15,
        _ => return None,
    };
    (body.get(cursor) == Some(&separator)).then_some(())?;
    cursor = cursor.checked_add(1_usize)?;
    let (second_axial, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let (radial_low, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    let (second_opposite, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    if body[0] == 0x15 {
        (body.get(cursor) == Some(&0x18)).then_some(())?;
        cursor = cursor.checked_add(1_usize)?;
    } else {
        let (repeated_radial_low, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        cursor = next;
        let scale = radial_low.abs().max(repeated_radial_low.abs()).max(1.0);
        ((radial_low - repeated_radial_low).abs() <= EPS_SURFACE_AGREEMENT * scale).then_some(())?;
    }
    let (radial_high, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    let (first_opposite, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    if body[0] == 0x15 {
        let (repeated_radial_high, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        cursor = next;
        let scale = radial_high.abs().max(repeated_radial_high.abs()).max(1.0);
        ((radial_high - repeated_radial_high).abs() <= EPS_SURFACE_AGREEMENT * scale)
            .then_some(())?;
    } else {
        let (_, next) = scalar::decode_model_reference_coordinate(body, cursor, cache)?;
        cursor = next;
    }
    (body.get(cursor..) == Some(&[0xf7, 0x19])).then_some(())?;

    let values = [
        first_axial,
        second_axial,
        radial_low,
        radial_high,
        second_opposite,
        first_opposite,
    ];
    values.into_iter().all(f64::is_finite).then_some(())?;
    let scale = values.into_iter().map(f64::abs).fold(1.0, f64::max);
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    let axial_midpoint = f64::midpoint(first_axial, first_opposite);
    close(axial_midpoint, f64::midpoint(second_axial, second_opposite)).then_some(())?;
    let radius = 0.5 * (radial_high - radial_low).abs();
    (radius > EPS_SURFACE_NONZERO * scale
        && close(f64::midpoint(radial_low, radial_high), 0.0)
        && (first_axial - first_opposite).abs() > EPS_SURFACE_NONZERO * scale
        && (second_axial - axial_midpoint).abs() > (first_axial - axial_midpoint).abs())
    .then_some(())?;

    PositionalCylinderFrame::new(
        [0.0, axial_midpoint, 0.0],
        [0.0, (first_axial - first_opposite).signum(), 0.0],
        [(radial_low - radial_high).signum(), 0.0, 0.0],
        radius,
        Some((first_opposite - first_axial).abs()),
    )
    .map(PositionalCylinderFrame::with_midpoint_origin)
}

fn decode_compact_y_axis_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    fn decode_values<const N: usize>(
        body: &[u8],
        cache: &scalar::ScalarCache,
        start: usize,
    ) -> Option<([f64; N], usize)> {
        let mut cursor = start;
        let mut values = [0.0; N];
        for slot in &mut values {
            let (value, next) =
                scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
            value.is_finite().then_some(())?;
            *slot = value;
            cursor = next;
        }
        Some((values, cursor))
    }
    let (
        axial_start,
        axial_end,
        transverse_center,
        transverse_edge,
        radial_low,
        radial_high,
        repeated_start,
        repeated_end,
    ) = match body.first()? {
        0x14 => {
            let (values, end) = decode_values::<9>(body, cache, 1)?;
            (end == body.len()).then_some(())?;
            let [axial_start, _, axial_end, transverse_center, repeated_start, radial_low, transverse_edge, repeated_end, radial_high] =
                values;
            (
                axial_start,
                axial_end,
                transverse_center,
                transverse_edge,
                radial_low,
                radial_high,
                repeated_start,
                repeated_end,
            )
        }
        0x12 => {
            let (leading, marker) = decode_values::<1>(body, cache, 1)?;
            (body.get(marker) == Some(&0x14)).then_some(())?;
            let (trailing, end) = decode_values::<7>(body, cache, marker.checked_add(1_usize)?)?;
            (end == body.len()).then_some(())?;
            let [axial_end, transverse_edge, repeated_start, radial_low, transverse_center, repeated_end, radial_high] =
                trailing;
            (
                leading[0],
                axial_end,
                transverse_center,
                transverse_edge,
                radial_low,
                radial_high,
                repeated_start,
                repeated_end,
            )
        }
        _ => return None,
    };
    let scale = [
        axial_start,
        axial_end,
        transverse_center,
        transverse_edge,
        radial_low,
        radial_high,
    ]
    .into_iter()
    .map(f64::abs)
    .fold(1.0, f64::max);
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    close(axial_start, repeated_start).then_some(())?;
    close(axial_end, repeated_end).then_some(())?;
    let radius = 0.5 * (radial_high - radial_low).abs();
    (radius > EPS_SURFACE_NONZERO * scale).then_some(())?;
    close((transverse_edge - transverse_center).abs(), radius).then_some(())?;
    let length = (axial_end - axial_start).abs();
    (length > EPS_SURFACE_NONZERO * scale).then_some(())?;
    PositionalCylinderFrame::new(
        [
            transverse_center,
            axial_start,
            f64::midpoint(radial_low, radial_high),
        ],
        [0.0, (axial_end - axial_start).signum(), 0.0],
        [(transverse_edge - transverse_center).signum(), 0.0, 0.0],
        radius,
        Some(length),
    )
}

fn decode_referenced_planar_envelope_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(
        body,
        cache,
        scalar::decode_tabulated_cylinder_first_coordinate,
    );
    let length = cursor.scalar()?;
    let first_radial = cursor.scalar()?;
    let first_axial = if body.get(cursor.offset) == Some(&0x18)
        && cursor
            .offset
            .checked_add(1_usize)
            .is_some_and(|next| matches!(body.get(next), Some(0x19 | 0x32)))
    {
        cursor.offset = cursor.offset.checked_add(1_usize)?;
        0.0
    } else {
        cursor.scalar()?
    };
    cursor.skip_model_ref(true)?;
    let second_radial = cursor.scalar()?;
    let second_axial = if cursor.expect(0x18).is_some() {
        0.0
    } else {
        cursor.scalar()?
    };
    let radius = cursor.scalar()?;
    let reversed = if cursor.offset == body.len() {
        false
    } else if matches!(cursor.rest(), Some([0xf7, 0x17 | 0x19])) {
        true
    } else {
        return None;
    };

    let values = [
        length,
        first_radial,
        first_axial,
        second_radial,
        second_axial,
        radius,
    ];
    values.iter().all(|value| value.is_finite()).then_some(())?;
    let scale = values.iter().map(|value| value.abs()).fold(1.0, f64::max);
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    close((second_axial - first_axial).abs(), length).then_some(())?;
    close((second_radial - first_radial).abs(), 2.0 * radius).then_some(())?;

    let radial_midpoint = f64::midpoint(first_radial, second_radial);
    let orientation = if reversed { -1.0 } else { 1.0 };
    let axial_sign = orientation * (second_axial - first_axial).signum();
    let radial_sign = orientation * (second_radial - first_radial).signum();
    PositionalCylinderFrame::new(
        [radial_midpoint, second_axial, 0.0],
        [0.0, axial_sign, 0.0],
        [radial_sign, 0.0, 0.0],
        radius,
        Some(length),
    )
}

type ScalarDecoder = fn(&[u8], usize, &scalar::ScalarCache) -> Option<(f64, usize)>;

struct ScalarCursor<'a> {
    body: &'a [u8],
    cache: &'a scalar::ScalarCache,
    offset: usize,
    decode: ScalarDecoder,
}

impl<'a> ScalarCursor<'a> {
    fn new(body: &'a [u8], cache: &'a scalar::ScalarCache, decode: ScalarDecoder) -> Self {
        Self {
            body,
            cache,
            offset: 0,
            decode,
        }
    }

    fn scalar(&mut self) -> Option<f64> {
        let (value, next) = (self.decode)(self.body, self.offset, self.cache)?;
        value.is_finite().then_some(())?;
        self.offset = next;
        Some(value)
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.body.get(self.offset) == Some(&byte)).then_some(())?;
        self.offset = self.offset.checked_add(1_usize)?;
        Some(())
    }

    fn skip_model_ref(&mut self, allow_32: bool) -> Option<()> {
        let head = self.body.get(self.offset).copied()?;
        (head == 0x19 || (allow_32 && head == 0x32)).then_some(())?;
        let (_, next) =
            scalar::decode_model_reference_coordinate(self.body, self.offset, self.cache)?;
        self.offset = next;
        Some(())
    }

    fn rest(&self) -> Option<&'a [u8]> {
        self.body.get(self.offset..)
    }
}

fn z_axis_cylinder_from_bounds(
    first_bound: f64,
    second_bound: f64,
    y: f64,
    z: f64,
    min_radius_factor: Option<f64>,
) -> Option<PositionalCylinderFrame> {
    let radius = 0.5 * (second_bound - first_bound).abs();
    if let Some(factor) = min_radius_factor {
        let scale = [first_bound, second_bound, z]
            .into_iter()
            .map(f64::abs)
            .fold(1.0, f64::max);
        (radius > factor * scale).then_some(())?;
    }
    PositionalCylinderFrame::new(
        [f64::midpoint(first_bound, second_bound), y, z],
        [0.0, 0.0, 1.0],
        [(second_bound - first_bound).signum(), 0.0, 0.0],
        radius,
        None,
    )
}

pub(super) fn decode_11_10_13_cylinder_witness(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let rest = body.strip_prefix(&[0x11, 0x10, 0x13])?;
    let mut cursor = ScalarCursor::new(rest, cache, scalar::decode_in_surface_row_lane);
    let auxiliary = cursor.scalar()?;
    (auxiliary == 0.0).then_some(())?;
    let first_bound = cursor.scalar()?;
    cursor.expect(0x10)?;
    let center = cursor.scalar()?;
    let second_bound = cursor.scalar()?;
    cursor.skip_model_ref(true)?;
    cursor.expect(0x0e)?;
    cursor.expect(0xf7)?;
    let (_, next) = psb::reference_id(rest, cursor.offset).ok()?;
    (next == rest.len()).then_some(())?;
    z_axis_cylinder_from_bounds(
        second_bound,
        first_bound,
        0.0,
        center,
        Some(super::EPS_INLINE_WITNESS),
    )
}

pub(super) fn decode_held_axis_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    decode_held_axis_cylinder_frame_body(body.strip_prefix(&CYLINDER_11_18_13_PREFIX)?, cache)
}

fn decode_held_axis_cylinder_frame_body(
    rest: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(
        rest,
        cache,
        scalar::decode_tabulated_cylinder_first_coordinate,
    );
    let held = cursor.scalar()?;
    let first_radial = cursor.scalar()?;
    cursor.expect(0x10)?;
    let first_axial = cursor.scalar()?;
    let second_radial = cursor.scalar()?;
    cursor.skip_model_ref(false)?;
    let second_axial = cursor.scalar()?;
    (cursor.rest() == Some(&[0xf7, 0x17])).then_some(())?;
    let scale = [held, first_radial, first_axial, second_radial, second_axial]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    ((second_axial - first_axial).abs() <= EPS_SURFACE_AGREEMENT * scale).then_some(())?;
    z_axis_cylinder_from_bounds(first_radial, second_radial, held, second_axial, None)
}

fn finish_axial_radial_cylinder_frame(
    cursor: &mut ScalarCursor<'_>,
    length: f64,
    first_axial: f64,
    radial_sample: f64,
    origin_at_first: bool,
) -> Option<PositionalCylinderFrame> {
    let second_axial = cursor.scalar()?;
    cursor.skip_model_ref(false)?;
    let radial_center = cursor.scalar()?;
    (cursor.rest() == Some(&[0xf7, 0x17])).then_some(())?;
    axial_radial_cylinder_frame(
        length,
        first_axial,
        radial_sample,
        second_axial,
        radial_center,
        origin_at_first,
    )
}

fn decode_axial_radial_cylinder_frame(
    rest: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(
        rest,
        cache,
        scalar::decode_tabulated_cylinder_first_coordinate,
    );
    let length = cursor.scalar()?;
    let first_axial = cursor.scalar()?;
    let origin_at_first = cursor.expect(0x10).is_some();
    let radial_sample = cursor.scalar()?;
    if !origin_at_first {
        cursor.expect(0x10)?;
    }
    finish_axial_radial_cylinder_frame(
        &mut cursor,
        length,
        first_axial,
        radial_sample,
        origin_at_first,
    )
}

fn axial_radial_cylinder_frame(
    length: f64,
    first_axial: f64,
    radial_sample: f64,
    second_axial: f64,
    radial_center: f64,
    origin_at_first: bool,
) -> Option<PositionalCylinderFrame> {
    let scale = [
        length,
        first_axial,
        radial_sample,
        second_axial,
        radial_center,
    ]
    .into_iter()
    .map(f64::abs)
    .fold(1.0, f64::max);
    (((second_axial - first_axial).abs() - length).abs() <= EPS_SURFACE_AGREEMENT * scale)
        .then_some(())?;
    let radius = (radial_sample - radial_center).abs();
    let (origin_x, axis_x) = if origin_at_first {
        (first_axial, (second_axial - first_axial).signum())
    } else {
        (second_axial, (first_axial - second_axial).signum())
    };
    PositionalCylinderFrame::new(
        [origin_x, 0.0, radial_center],
        [axis_x, 0.0, 0.0],
        [0.0, 0.0, -(radial_sample - radial_center).signum()],
        radius,
        Some(length),
    )
}

fn solve_six_scalar_envelope(
    envelope: [f64; 6],
    origin: [f64; 3],
    radius: f64,
    require_radial_midpoint: bool,
    close: impl Fn(f64, f64) -> bool,
) -> Option<(usize, usize, f64)> {
    let length = envelope[0];
    let (axis_index, radial_index, first_axial, second_axial) = cadmpeg_core::decode::exactly_one(
        [
            (
                0_usize,
                1_usize,
                envelope[1],
                envelope[4],
                envelope[2],
                envelope[5],
            ),
            (
                1_usize,
                0_usize,
                envelope[2],
                envelope[5],
                envelope[1],
                envelope[4],
            ),
        ]
        .into_iter()
        .filter_map(
            |(axis_index, radial_index, first_axial, second_axial, first_radial, second_radial)| {
                (close((first_axial - second_axial).abs(), length)
                    && close((first_radial - second_radial).abs(), 2.0 * radius)
                    && (!require_radial_midpoint
                        || close(
                            origin[radial_index],
                            f64::midpoint(first_radial, second_radial),
                        )))
                .then_some((
                    axis_index,
                    radial_index,
                    first_axial,
                    second_axial,
                ))
            },
        ),
    )?;
    let origin_at_first = close(origin[axis_index], first_axial);
    let origin_at_second = close(origin[axis_index], second_axial);
    (origin_at_first ^ origin_at_second).then_some(())?;
    let sign = if origin_at_first {
        (second_axial - first_axial).signum()
    } else {
        (first_axial - second_axial).signum()
    };
    Some((axis_index, radial_index, sign))
}

fn read_six_scalar_envelope(rest: &[u8], cache: &scalar::ScalarCache) -> Option<([f64; 6], usize)> {
    let mut cursor = ScalarCursor::new(rest, cache, scalar::decode_in_surface_row_lane);
    let mut envelope = [0.0; 6];
    for value in &mut envelope {
        *value = cursor.scalar()?;
    }
    Some((envelope, cursor.offset))
}

fn decode_local_system_cylinder_frame(
    rest: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let (envelope, cursor) = read_six_scalar_envelope(rest, cache)?;
    let (radius_start, radius) = unique_terminal_positive_scalar(rest, cursor)?;
    let slots = cadmpeg_core::decode::exactly_one((cursor..radius_start).filter_map(|start| {
        scalar::decode_positional_plane_local_system_slots(rest.get(start..radius_start)?, cache)
            .map(cadmpeg_ir::scalar::FiniteVector::get)
    }))?;
    let length = envelope[0];
    let scale = envelope
        .iter()
        .chain(slots.iter())
        .chain([radius, length].iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let close = |first: f64, second: f64| (first - second).abs() <= EPS_SURFACE_AGREEMENT * scale;
    let [support, .., origin] = local_system_lanes(slots);
    let (axis_index, _, sign) = solve_six_scalar_envelope(envelope, origin, radius, false, close)?;
    let mut axis = [0.0; 3];
    axis[axis_index] = sign;
    let magnitude = crate::vecmath::dot(support, support).sqrt();
    (magnitude.is_finite() && magnitude > 0.0).then_some(())?;
    (support[axis_index].abs() <= EPS_SURFACE_AGREEMENT * magnitude).then_some(())?;
    let ref_direction = support.map(|value| sign * value / magnitude);
    PositionalCylinderFrame::new(origin, axis, ref_direction, radius, Some(length))
}

fn decode_zero_support_cylinder_frame(
    rest: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    const ZERO_SUPPORT: &[u8] = &[0x0f, 0x18, 0xe6, 0x10, 0x18, 0x0f, 0x18];
    let (envelope, cursor) = read_six_scalar_envelope(rest, cache)?;
    let (origin, radius) =
        decode_zero_support_cylinder_origin_radius(rest, cursor, ZERO_SUPPORT, cache)?;
    let length = envelope[0];
    let scale = envelope
        .iter()
        .chain(origin.iter())
        .chain([radius, length].iter())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let close = |first: f64, second: f64| (first - second).abs() <= EPS_SURFACE_AGREEMENT * scale;
    let (axis_index, radial_index, sign) =
        solve_six_scalar_envelope(envelope, origin, radius, true, close)?;
    let mut axis = [0.0; 3];
    axis[axis_index] = sign;
    let mut ref_direction = [0.0; 3];
    ref_direction[radial_index] =
        (*envelope.get(4_usize.checked_add(radial_index)?)? - origin[radial_index]).signum();
    PositionalCylinderFrame::new(origin, axis, ref_direction, radius, Some(length))
}

fn decode_signed_zero_support_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    const ZERO_SUPPORT: &[u8] = &[0x10, 0x18, 0xe6, 0x0f, 0x18, 0x0f, 0x18];
    (body.first() == Some(&0x11)).then_some(())?;
    let (signed_length, mut cursor) = scalar::decode_in_surface_row_lane(body, 1, cache)?;
    (signed_length.is_finite() && signed_length != 0.0 && body.get(cursor) == Some(&0x13))
        .then_some(())?;
    cursor = cursor.checked_add(1_usize)?;
    let mut stored = [0.0; 6];
    for value in &mut stored {
        let (decoded, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let (origin, radius) =
        decode_zero_support_cylinder_origin_radius(body, cursor, ZERO_SUPPORT, cache)?;

    let first = [stored[1], stored[2], stored[0]];
    let second = [stored[4], stored[5], stored[3]];
    let mut corners = AxisAlignedCorners::new(first, second, Some(signed_length));
    let scale = corners
        .scale
        .max(origin.into_iter().map(f64::abs).fold(radius, f64::max));
    corners.scale = scale;
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    let AxisAlignedCylinderAxes {
        axis: axis_index,
        diameter: diameter_index,
        radius: radius_index,
    } = cadmpeg_core::decode::exactly_one(crate::axis::Axis::ALL.into_iter().filter_map(
        |candidate| {
            let axes = corners.axes(candidate)?;
            (close(corners.spans[axes.radius], radius)
                && close(corners.spans[axes.axis], signed_length.abs()))
            .then_some(axes)
        },
    ))?;
    close(
        origin[diameter_index],
        f64::midpoint(first[diameter_index], second[diameter_index]),
    )
    .then_some(())?;
    let radius_origin_at_first = close(origin[radius_index], first[radius_index]);
    let radius_origin_at_second = close(origin[radius_index], second[radius_index]);
    (radius_origin_at_first ^ radius_origin_at_second).then_some(())?;
    let axis_origin_at_first = close(origin[axis_index], first[axis_index]);
    let axis_origin_at_second = close(origin[axis_index], second[axis_index]);
    (axis_origin_at_first ^ axis_origin_at_second).then_some(())?;

    let other_axis = if axis_origin_at_first {
        second[axis_index]
    } else {
        first[axis_index]
    };
    let mut axis = [0.0; 3];
    axis[axis_index] = (other_axis - origin[axis_index]).signum();
    let mut ref_direction = [0.0; 3];
    ref_direction[diameter_index] = if signed_length.is_sign_negative() {
        -(second[diameter_index] - first[diameter_index]).signum()
    } else {
        (second[diameter_index] - first[diameter_index]).signum()
    };
    PositionalCylinderFrame::new(
        origin,
        axis,
        ref_direction,
        radius,
        Some(signed_length.abs()),
    )
}

fn decode_signed_axis_aligned_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(body, cache, scalar::decode_in_surface_row_lane);
    cursor.expect(0x11)?;
    let signed_length = cursor.scalar()?;
    (signed_length != 0.0).then_some(())?;
    cursor.expect(0x13)?;
    let auxiliary = cursor.scalar()?;
    let mut corner_pair = [[0.0; 3]; 2];
    for coordinate in corner_pair.iter_mut().flatten() {
        *coordinate = cursor.scalar()?;
    }
    let orientation = if cursor.offset == body.len() {
        AxisAlignedCornerOrientation::SecondToFirst
    } else if cursor.rest() == Some(&[0xf7, 0x17]) {
        AxisAlignedCornerOrientation::FirstToSecond
    } else {
        return None;
    };
    let corners = AxisAlignedCorners::new(corner_pair[0], corner_pair[1], Some(signed_length));
    (auxiliary.abs() < signed_length.abs()).then_some(())?;
    let witnesses = crate::axis::Axis::ALL
        .into_iter()
        .filter(|axis| corners.close(corners.spans[axis.index()], signed_length.abs()));
    let model_axis = cadmpeg_core::decode::exactly_one(witnesses)?;
    let axes = corners.axes(model_axis)?;
    (corners.spans[axes.radius] > EPS_SURFACE_NONZERO * corners.scale).then_some(())?;
    corners.frame(axes, orientation, signed_length.abs())
}

fn decode_signed_axial_radial_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(body, cache, scalar::decode_in_surface_row_lane);
    cursor.expect(0x11)?;
    let signed_length = cursor.scalar()?;
    (signed_length != 0.0).then_some(())?;
    cursor.expect(0x13)?;
    let auxiliary = cursor.scalar()?;
    (auxiliary.abs() < signed_length.abs()).then_some(())?;
    let first_axial = cursor.scalar()?;
    let radial_sample = cursor.scalar()?;
    cursor.expect(0xe4)?;
    finish_axial_radial_cylinder_frame(
        &mut cursor,
        signed_length.abs(),
        first_axial,
        radial_sample,
        false,
    )
}

fn decode_signed_radial_envelope_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    (body.first() == Some(&0x11)).then_some(())?;
    let (leading, mut cursor) = scalar::decode_in_surface_row_lane(body, 1, cache)?;
    (leading.is_finite() && body.get(cursor) == Some(&0x13)).then_some(())?;
    cursor = cursor.checked_add(1_usize)?;
    let mut values = [0.0; 7];
    let mut terminal_zero = false;
    for (index, value) in values.iter_mut().enumerate() {
        if index == 6
            && body.get(cursor) == Some(&0x18)
            && cursor.checked_add(1_usize) == Some(body.len())
        {
            *value = 0.0;
            cursor = cursor.checked_add(1_usize)?;
            terminal_zero = true;
            continue;
        }
        let (decoded, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let reversed_trailer = if cursor == body.len() {
        false
    } else if body.get(cursor..) == Some(&[0xf7, 0x19]) {
        true
    } else {
        return None;
    };
    let terminal_zero_negative_form = terminal_zero
        && !reversed_trailer
        && leading.is_sign_negative()
        && values[0].abs() < leading.abs();
    let (signed_length, auxiliary, reversed) = if reversed_trailer || terminal_zero_negative_form {
        (leading, values[0], true)
    } else {
        (values[0], leading, false)
    };
    (signed_length != 0.0
        && reversed == signed_length.is_sign_negative()
        && auxiliary.abs() < signed_length.abs())
    .then_some(())?;

    let first_radial = [values[1], values[2]];
    let second_radial = [values[4], values[5]];
    let mut corners = AxisAlignedCorners::new(
        [values[1], values[2], 0.0],
        [values[4], values[5], 0.0],
        Some(leading.abs().max(signed_length.abs())),
    );
    let scale = corners
        .scale
        .max(values[0].abs())
        .max(values[3].abs())
        .max(values[6].abs());
    corners.scale = scale;
    let AxisAlignedCylinderAxes {
        diameter: diameter_index,
        radius: radius_index,
        ..
    } = corners.axes(crate::axis::Axis::Z)?;
    let radius = corners.spans[radius_index];
    (radius > EPS_CYLINDER_GEOMETRY_MIN * scale).then_some(())?;

    let axial_end = values[6];
    let axial_start = axial_end - signed_length.abs();
    let axial_sample = values[3];
    (axial_sample >= axial_start - EPS_CYLINDER_GEOMETRY_RELATIVE * scale
        && axial_sample <= axial_end + EPS_CYLINDER_GEOMETRY_RELATIVE * scale)
        .then_some(())?;
    let mut origin = [0.0; 3];
    origin[diameter_index] =
        f64::midpoint(first_radial[diameter_index], second_radial[diameter_index]);
    origin[radius_index] = second_radial[radius_index];
    origin[2] = if reversed { axial_end } else { axial_start };
    let mut axis = [0.0; 3];
    axis[2] = if reversed { -1.0 } else { 1.0 };
    let mut ref_direction = [0.0; 3];
    ref_direction[diameter_index] =
        axis[2] * (second_radial[diameter_index] - first_radial[diameter_index]).signum();
    PositionalCylinderFrame::new(
        origin,
        axis,
        ref_direction,
        radius,
        Some(signed_length.abs()),
    )
}

fn decode_precise_center_edge_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    (body.first() == Some(&0x18)).then_some(())?;
    let (control, mut cursor) = scalar::decode_in_surface_row_lane(body, 2, cache)?;
    (control.is_finite() && cursor == 9).then_some(())?;
    let mut values = [0.0; 7];
    for value in &mut values {
        let (decoded, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (body.get(cursor..) == Some(&[0xf7, 0x19])).then_some(())?;

    let signed_length = values[0];
    (signed_length != 0.0).then_some(())?;
    let first = [values[1], values[2], values[3]];
    let second = [values[4], values[5], values[6]];
    let spans = std::array::from_fn::<_, 3, _>(|index| (second[index] - first[index]).abs());
    let scale = values.iter().map(|value| value.abs()).fold(1.0, f64::max);
    let close =
        |left: f64, right: f64| (left - right).abs() <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale;
    let (first_radial, second_radial, axis_index) = cadmpeg_core::decode::exactly_one(
        [(0, 1, 2), (0, 2, 1), (1, 2, 0)].into_iter().filter_map(
            |(first_radial, second_radial, axis_index)| {
                (close(spans[first_radial], spans[second_radial])
                    && spans[first_radial] > EPS_CYLINDER_GEOMETRY_MIN * scale
                    && spans[axis_index] > spans[first_radial])
                    .then_some((first_radial, second_radial, axis_index))
            },
        ),
    )?;
    let radius = spans[first_radial];
    let origin_axial = second[axis_index] + signed_length;
    let lower = origin_axial.min(second[axis_index]);
    let upper = origin_axial.max(second[axis_index]);
    (first[axis_index] >= lower - EPS_CYLINDER_GEOMETRY_RELATIVE * scale
        && first[axis_index] <= upper + EPS_CYLINDER_GEOMETRY_RELATIVE * scale)
        .then_some(())?;

    let mut origin = first;
    origin[axis_index] = origin_axial;
    let mut axis = [0.0; 3];
    axis[axis_index] = -signed_length.signum();
    let reference_index = first_radial.max(second_radial);
    let mut ref_direction = [0.0; 3];
    ref_direction[reference_index] = (second[reference_index] - first[reference_index]).signum();
    PositionalCylinderFrame::new(
        origin,
        axis,
        ref_direction,
        radius,
        Some(signed_length.abs()),
    )
}

fn decode_precise_held_center_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    (body.first() == Some(&0x18)).then_some(())?;
    let (control, mut cursor) = scalar::decode_in_surface_row_lane(body, 3, cache)?;
    (control.is_finite() && cursor == 10).then_some(())?;
    let decode = |cursor| {
        let (value, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        value.is_finite().then_some((value, next))
    };
    let (signed_length, next) = decode(cursor)?;
    cursor = next;
    let (first_axial, next) = decode(cursor)?;
    cursor = next;
    let (held_center, next) = decode(cursor)?;
    cursor = next;
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    let (first_radius, next) = decode(cursor)?;
    cursor = next;
    let (second_axial, next) = decode(cursor)?;
    cursor = next;
    let (radial_edge, next) = decode(cursor)?;
    cursor = next;
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    let (second_radius, next) = decode(cursor)?;
    (body.get(next..) == Some(&[0xf7, 0x19])).then_some(())?;

    let scale = [
        signed_length,
        first_axial,
        held_center,
        first_radius,
        second_axial,
        radial_edge,
        second_radius,
    ]
    .into_iter()
    .map(f64::abs)
    .fold(1.0, f64::max);
    let close = |left: f64, right: f64| (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale;
    (signed_length != 0.0
        && first_radius > EPS_SURFACE_NONZERO * scale
        && close(first_radius, second_radius)
        && close((radial_edge - held_center).abs(), first_radius))
    .then_some(())?;
    let origin_axial = first_axial - signed_length;
    let lower = first_axial.min(origin_axial);
    let upper = first_axial.max(origin_axial);
    (second_axial >= lower - EPS_SURFACE_AGREEMENT * scale
        && second_axial <= upper + EPS_SURFACE_AGREEMENT * scale
        && (second_axial - origin_axial).abs() <= first_radius + EPS_SURFACE_AGREEMENT * scale)
        .then_some(())?;
    PositionalCylinderFrame::new(
        [origin_axial, held_center, held_center],
        [signed_length.signum(), 0.0, 0.0],
        [0.0, 0.0, (radial_edge - held_center).signum()],
        first_radius,
        Some(signed_length.abs()),
    )
}

pub(super) fn decode_local_system_suffix_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    let (radius_start, radius) = unique_terminal_positive_scalar(body, 1)?;
    cadmpeg_core::decode::exactly_one((0..radius_start).filter_map(|start| {
        let slots = scalar::decode_positional_cylinder_local_system_slots(
            body.get(start..radius_start)?,
            cache,
        )?;
        cylinder_frame_from_local_system(&slots.get(), radius)
    }))
}

pub(super) fn decode_compound_local_system_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    // Twelve scalar slots, each at most 9 bytes (`0xed` + 8 payload bytes).
    const LOCAL_SYSTEM_BYTE_SPAN: usize = 12 * 10;
    let close_starts: Vec<usize> = (1_usize..body.len())
        .filter(|&start| {
            start.checked_sub(1_usize).and_then(|prev| body.get(prev))
                == Some(&psb::token::COMPOUND_CLOSE)
        })
        .collect();
    if close_starts.is_empty() {
        return None;
    }
    let mut candidate = None;
    let mut window_start = 0usize;
    for radius_start in 1..body.len() {
        let Some((radius, radius_end)) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, radius_start, cache)
                .or_else(|| scalar::decode(body, radius_start))
        else {
            continue;
        };
        if !radius.is_finite()
            || radius <= 0.0
            || body.get(radius_end) != Some(&psb::token::COMPOUND_CLOSE)
        {
            continue;
        }
        while window_start < close_starts.len()
            && close_starts[window_start] < radius_start
            && radius_start
                .checked_sub(close_starts[window_start])
                .is_some_and(|span| span > LOCAL_SYSTEM_BYTE_SPAN)
        {
            let Some(next) = window_start.checked_add(1_usize) else {
                break;
            };
            window_start = next;
        }
        for &start in &close_starts[window_start..] {
            if start >= radius_start {
                break;
            }
            let Some(slots) = body.get(start..radius_start).and_then(|bytes| {
                scalar::decode_positional_cylinder_local_system_slots(bytes, cache)
            }) else {
                continue;
            };
            if candidate.is_some() {
                return None;
            }
            candidate = Some((slots.get(), radius));
        }
    }
    let (slots, radius) = candidate?;
    cylinder_frame_from_local_system(&slots, radius)
}

fn cylinder_frame_from_local_system(
    slots: &[f64; 12],
    radius: f64,
) -> Option<PositionalCylinderFrame> {
    let unit = |vector: [f64; 3]| {
        let magnitude = crate::vecmath::dot(vector, vector).sqrt();
        (magnitude.is_finite() && magnitude > 0.0)
            .then(|| (vector.map(|value| value / magnitude), magnitude))
    };
    let [stored_first, stored_second, _, origin] = local_system_lanes(*slots);
    let (first, first_magnitude) = unit(stored_first)?;
    let (second, second_magnitude) = unit(stored_second)?;
    let scale = first_magnitude.max(second_magnitude).max(1.0);
    ((first_magnitude - second_magnitude).abs() <= EPS_SURFACE_AGREEMENT * scale).then_some(())?;
    (crate::vecmath::dot(first, second).abs() <= EPS_SUPPORT_ORTHOGONALITY).then_some(())?;
    let (axis, _) = unit(crate::vecmath::cross(first, second))?;
    PositionalCylinderFrame::new(origin, axis, first, radius, None)
}

fn decode_zero_support_cylinder_origin_radius(
    body: &[u8],
    start: usize,
    zero_support: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<([f64; 3], f64)> {
    let (radius_start, radius) = unique_terminal_positive_scalar(body, start)?;
    let search_start = start.checked_add(zero_support.len())?;
    let mut origin = None;
    for origin_start in search_start..radius_start {
        let prefix_start = origin_start.checked_sub(zero_support.len())?;
        if body.get(prefix_start..origin_start) != Some(zero_support) {
            continue;
        }
        let Some(candidate) =
            decode_positional_cylinder_origin(body, origin_start, radius_start, cache)
        else {
            continue;
        };
        if origin.is_some() {
            return None;
        }
        origin = Some(candidate);
    }
    Some((origin?, radius))
}

pub(super) fn unique_terminal_positive_scalar(body: &[u8], start: usize) -> Option<(usize, f64)> {
    cadmpeg_core::decode::exactly_one((start..body.len()).filter_map(|offset| {
        let (value, end) = scalar::decode(body, offset)?;
        (end == body.len() && value.is_finite() && value > 0.0).then_some((offset, value))
    }))
}

fn decode_positional_cylinder_origin(
    body: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<[f64; 3]> {
    let mut cursor = start;
    let mut origin = [0.0; 3];
    for (index, value) in origin.iter_mut().enumerate() {
        if body.get(cursor) == Some(&0x18) && cursor.checked_add(1_usize) == Some(end) {
            *value = 0.0;
            cursor = cursor.checked_add(1_usize)?;
            continue;
        }
        let row = scalar::decode_in_row_lane(body, cursor, cache);
        let (decoded, next) = match index {
            0 => row.or_else(|| {
                scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
            })?,
            _ => row.or_else(|| {
                scalar::decode_tabulated_cylinder_second_coordinate(body, cursor, cache)
            })?,
        };
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (cursor == end).then_some(origin)
}

fn decode_seven_scalar_axis_aligned_cylinder(
    rest: &[u8],
    cache: &scalar::ScalarCache,
    decode_scalar: ScalarDecoder,
    allow_ref_tail: bool,
    keep_length: bool,
) -> Option<PositionalCylinderFrame> {
    let mut cursor = ScalarCursor::new(rest, cache, decode_scalar);
    let mut values = [0.0; 7];
    for value in &mut values {
        *value = cursor.scalar()?;
    }
    let orientation = if cursor.offset == rest.len() {
        AxisAlignedCornerOrientation::SecondToFirst
    } else if allow_ref_tail && matches!(cursor.rest(), Some([0xf7, 0x17 | 0x19])) {
        AxisAlignedCornerOrientation::FirstToSecond
    } else {
        return None;
    };
    let length = PositiveLength::new(values[0])?;
    axis_aligned_cylinder_from_corners(
        [values[1], values[2], values[3]],
        [values[4], values[5], values[6]],
        keep_length.then_some(length),
        orientation,
    )
}

#[derive(Clone, Copy)]
enum AxisAlignedCornerOrientation {
    FirstToSecond,
    SecondToFirst,
}

#[derive(Clone, Copy)]
struct AxisAlignedCylinderAxes {
    axis: usize,
    diameter: usize,
    radius: usize,
}

#[derive(Clone, Copy)]
struct AxisAlignedCorners {
    first: [f64; 3],
    second: [f64; 3],
    spans: [f64; 3],
    scale: f64,
}

impl AxisAlignedCorners {
    fn new(first: [f64; 3], second: [f64; 3], extent: Option<f64>) -> Self {
        Self {
            first,
            second,
            spans: std::array::from_fn(|index| (second[index] - first[index]).abs()),
            scale: first
                .iter()
                .chain(second.iter())
                .copied()
                .chain(extent)
                .map(f64::abs)
                .fold(1.0, f64::max),
        }
    }
    fn close(&self, left: f64, right: f64) -> bool {
        (left - right).abs() <= EPS_SURFACE_AGREEMENT * self.scale
    }
    fn axes(&self, axis: crate::axis::Axis) -> Option<AxisAlignedCylinderAxes> {
        let [left, right] = axis.complement().map(crate::axis::Axis::index);
        let (diameter, radius) = match (
            self.close(self.spans[left], 2.0 * self.spans[right]),
            self.close(self.spans[right], 2.0 * self.spans[left]),
        ) {
            (true, false) => (left, right),
            (false, true) => (right, left),
            _ => return None,
        };
        Some(AxisAlignedCylinderAxes {
            axis: axis.index(),
            diameter,
            radius,
        })
    }
    fn frame(
        &self,
        axes: AxisAlignedCylinderAxes,
        orientation: AxisAlignedCornerOrientation,
        length: f64,
    ) -> Option<PositionalCylinderFrame> {
        let (from, to) = match orientation {
            AxisAlignedCornerOrientation::FirstToSecond => (self.first, self.second),
            AxisAlignedCornerOrientation::SecondToFirst => (self.second, self.first),
        };
        let mut origin = self.second;
        origin[axes.axis] = from[axes.axis];
        origin[axes.diameter] =
            f64::midpoint(self.first[axes.diameter], self.second[axes.diameter]);
        let mut axis = [0.0; 3];
        axis[axes.axis] = (to[axes.axis] - from[axes.axis]).signum();
        let mut ref_direction = [0.0; 3];
        ref_direction[axes.diameter] = (to[axes.diameter] - from[axes.diameter]).signum();
        PositionalCylinderFrame::new(
            origin,
            axis,
            ref_direction,
            self.spans[axes.radius],
            Some(length),
        )
    }
}

fn axis_aligned_cylinder_from_corners(
    first: [f64; 3],
    second: [f64; 3],
    stored_length: Option<PositiveLength>,
    orientation: AxisAlignedCornerOrientation,
) -> Option<PositionalCylinderFrame> {
    let corners = AxisAlignedCorners::new(first, second, stored_length.map(PositiveLength::get));
    let candidates = crate::axis::Axis::ALL.into_iter().filter_map(|axis| {
        let axes = corners.axes(axis)?;
        stored_length
            .is_none_or(|length| corners.close(corners.spans[axes.axis], length.get()))
            .then_some(axes)
    });
    let axes = cadmpeg_core::decode::exactly_one(candidates)?;
    corners.frame(axes, orientation, corners.spans[axes.axis])
}

#[cfg(test)]
mod tests;
