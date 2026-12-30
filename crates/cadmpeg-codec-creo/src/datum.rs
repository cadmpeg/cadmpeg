// SPDX-License-Identifier: Apache-2.0
//! Standard model-space datum planes stored in `ActDatums`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod boundary_planes;
pub(crate) mod definitions;
pub(crate) mod entities;
pub(crate) mod plane_frames;

use cadmpeg_core::bytes::find_from as find;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::scalar;
use crate::surface::cylinder_frame_readers::positional_cylinder_frames_agree;
use crate::surface::row_prefix::named_row_identifier;
use crate::surface::{PositionalCylinderFrame, SurfaceKind, SurfaceParameterRecord, SurfaceRow};

const EPS_ACTIVE_CYLINDER_RELATIVE: f64 = 1.0e-9;
const EPS_ACTIVE_CYLINDER_MIN: f64 = 1.0e-12;

const EPS_DATUM_COORDINATE_AGREEMENT: f64 = 1.0e-9;

use crate::axis::Axis;
use cadmpeg_ir::scalar::FiniteReal;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DatumPlane {
    pub(crate) axis: Axis,
    offset: FiniteReal,
}

impl DatumPlane {
    pub(crate) fn new(axis: Axis, offset: f64) -> Option<Self> {
        Some(Self {
            axis,
            offset: FiniteReal::new(offset)?,
        })
    }
    pub(crate) fn offset(self) -> f64 {
        self.offset.get()
    }
    pub(crate) fn normal(self) -> [f64; 3] {
        match self.axis {
            Axis::X => [1.0, 0.0, 0.0],
            Axis::Y => [0.0, 1.0, 0.0],
            Axis::Z => [0.0, 0.0, 1.0],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumPlaneRecord {
    pub(crate) id: u32,
    pub(crate) feature_id: u32,
    plane: DatumPlane,
    stored_frame: Option<crate::surface::PositionalFrame>,
    opposite_offset: FiniteReal,
    in_plane_corners: [[Option<FiniteReal>; 2]; 2],
    pub(crate) offset_in_payload: usize,
}

impl DatumPlaneRecord {
    pub(crate) fn new(
        id: u32,
        feature_id: u32,
        plane: DatumPlane,
        opposite_offset: f64,
        corners: [[Option<f64>; 2]; 2],
        offset_in_payload: usize,
    ) -> Option<Self> {
        let opposite_offset = FiniteReal::new(opposite_offset)?;
        let scale = plane
            .offset()
            .abs()
            .max(opposite_offset.get().abs())
            .max(1.0);
        if (plane.offset() - opposite_offset.get()).abs() > EPS_DATUM_COORDINATE_AGREEMENT * scale {
            return None;
        }
        let mut in_plane_corners = [[None; 2]; 2];
        for (i, row) in corners.into_iter().enumerate() {
            for (j, value) in row.into_iter().enumerate() {
                in_plane_corners[i][j] = match value {
                    Some(value) => Some(FiniteReal::new(value)?),
                    None => None,
                };
            }
        }
        Some(Self {
            id,
            feature_id,
            plane,
            stored_frame: None,
            opposite_offset,
            in_plane_corners,
            offset_in_payload,
        })
    }
    pub(crate) fn stored_frame(&self) -> Option<crate::surface::PositionalFrame> {
        self.stored_frame
    }
    pub(crate) fn plane(&self) -> DatumPlane {
        self.plane
    }
    pub(crate) fn corners(&self) -> [[Option<f64>; 3]; 2] {
        let [u, v] = self.plane.axis.complement().map(Axis::index);
        let offsets = [self.plane.offset(), self.opposite_offset.get()];
        std::array::from_fn(|index| {
            let mut corner = [None; 3];
            corner[self.plane.axis.index()] = Some(offsets[index]);
            corner[u] = self.in_plane_corners[index][0].map(FiniteReal::get);
            corner[v] = self.in_plane_corners[index][1].map(FiniteReal::get);
            corner
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DatumCylinder {
    pub(crate) id: u32,
    pub(crate) feature_id: u32,
    /// Native row orientation: `true` when the row stores `0xf6`.
    pub(crate) reversed: bool,
    pub(crate) frame: PositionalCylinderFrame,
    pub(crate) offset_in_payload: usize,
}

pub(crate) enum ActiveDatumPlane {
    AxisAligned(DatumPlaneRecord),
    Tilted(plane_frames::StoredPlane),
}

pub(crate) fn planes(
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<DatumPlaneRecord> {
    planes_and_frames(payload, losses)
        .into_iter()
        .filter_map(|plane| match plane {
            ActiveDatumPlane::AxisAligned(record) => Some(record),
            ActiveDatumPlane::Tilted(_) => None,
        })
        .collect()
}

pub(crate) fn planes_and_frames(
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<ActiveDatumPlane> {
    let rows = crate::surface::counted_row_bounds(payload);
    let mut planes = Vec::new();
    for (index, (row, frame_end)) in rows.iter().enumerate().filter(|(_, (row, _))| {
        row.id != 0
            && row.kind == SurfaceKind::Plane
            && row.boundary_type == crate::surface::BoundaryType::Code01
            && row.next_surface == 0
    }) {
        let row_end = index
            .checked_add(1)
            .and_then(|next| rows.get(next))
            .map_or(*frame_end, |(next, _)| (*frame_end).min(next.offset));
        if let Some(plane) = positional_plane(payload, row, row_end, losses) {
            planes.push(plane);
        }
    }
    planes
}

pub(crate) fn cylinders(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DatumCylinder>, CodecError> {
    let rows = crate::surface::rows(payload);
    let cache = scalar::ScalarCache::from_section(payload);
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let prototypes = crate::surface::named_prototype_records(ctx, payload, &mut refusals)?;
    for refusal in refusals.take_records() {
        losses.push(crate::loss::CreoLossCode::SurfacePrototypeFieldRetained.note(refusal));
    }
    let parameters = crate::surface::parameter_records_for_rows_cached(
        ctx,
        &cache,
        payload,
        &rows,
        &prototypes,
        None,
        losses,
    )?;
    let frame_bounds = crate::surface::complete_surface_array_bounds(payload);
    let mut cylinders = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.id != 0 && row.kind == SurfaceKind::Cylinder)
    {
        let Some(parameter) = crate::surface::unique_surface_parameter(&parameters, row.id) else {
            continue;
        };
        if parameter.offset != row.offset || parameter.rotation_cylinder_refused() {
            continue;
        }
        let named = crate::surface::cylinder_frame_readers::named_rotation_cylinder_frame(
            row,
            parameter,
            &rows,
            &prototypes,
            &frame_bounds,
            &cache,
        );
        let frame = parameter
            .positional_cylinder_frame()
            .or_else(|| match named {
                Some(frame) => frame.frame(),
                None => active_cylinder_frame(row, parameter),
            });
        if let Some(frame) = frame {
            cylinders.push(DatumCylinder {
                id: row.id,
                feature_id: row.feature_id,
                reversed: row.reversed,
                frame,
                offset_in_payload: row.offset,
            });
        }
    }
    Ok(cylinders)
}

/// Decode the bounded active-datum cylinder envelope used by type-24 rows.
///
/// The terminal seven-slot frame stores one signed axial span followed by two
/// opposite envelope corners. A preceding scalar frame may carry the signed
/// span in split forms. The three corner-coordinate spans are a diameter, the
/// axial length, and one radius; their 2:1:1 relationship is the admission
/// invariant. The second corner is the oriented axial end and the first
/// corner supplies the held radial coordinate.
fn active_cylinder_frame(
    row: &SurfaceRow,
    parameter: &SurfaceParameterRecord,
) -> Option<PositionalCylinderFrame> {
    (row.kind == crate::surface::SurfaceKind::Cylinder
        && matches!(
            row.boundary_type,
            crate::surface::BoundaryType::Code00 | crate::surface::BoundaryType::Code01
        ))
    .then_some(())?;
    let terminal = parameter.terminal_scalar_frame()?;
    let [length_slot, corner0, corner1, corner2, corner3, corner4, corner5] =
        terminal.slots.as_slice()
    else {
        return None;
    };
    let terminal_values = [
        length_slot.value?,
        corner0.value?,
        corner1.value?,
        corner2.value?,
        corner3.value?,
        corner4.value?,
        corner5.value?,
    ];
    terminal_values
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let preceding_count = parameter.scalar_frames.len().checked_sub(1)?;
    let preceding_values = parameter
        .scalar_frames
        .iter()
        .take(preceding_count)
        .flat_map(|frame| frame.slots.iter().filter_map(|slot| slot.value));
    let lengths = std::iter::once(length_slot.value?).chain(preceding_values);
    let corners = [
        [terminal_values[1], terminal_values[2], terminal_values[3]],
        [terminal_values[4], terminal_values[5], terminal_values[6]],
    ];
    let spans =
        std::array::from_fn::<_, 3, _>(|index| (corners[1][index] - corners[0][index]).abs());
    let scale = terminal_values
        .into_iter()
        .chain(spans)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let close =
        |first: f64, second: f64| (first - second).abs() <= EPS_ACTIVE_CYLINDER_RELATIVE * scale;
    let mut selected = None;
    for signed_length in lengths {
        if !signed_length.is_finite() || signed_length == 0.0 {
            continue;
        }
        let length = signed_length.abs();
        let mut axis_indices = (0..3).filter(|index| close(spans[*index], length));
        let Some(axis_index) = axis_indices.next() else {
            continue;
        };
        if axis_indices.next().is_some() {
            continue;
        }
        let [first_radial, second_radial] = match axis_index {
            0 => [1, 2],
            1 => [0, 2],
            2 => [0, 1],
            _ => continue,
        };
        let (diameter_index, radius_index) =
            if close(spans[first_radial], 2.0 * spans[second_radial]) {
                (first_radial, second_radial)
            } else if close(spans[second_radial], 2.0 * spans[first_radial]) {
                (second_radial, first_radial)
            } else {
                continue;
            };
        let radius = spans[diameter_index] * 0.5;
        if radius <= EPS_ACTIVE_CYLINDER_MIN * scale
            || spans[radius_index] <= EPS_ACTIVE_CYLINDER_MIN * scale
        {
            continue;
        }
        let mut origin = [0.0; 3];
        origin[diameter_index] =
            f64::midpoint(corners[0][diameter_index], corners[1][diameter_index]);
        origin[axis_index] = corners[1][axis_index];
        origin[radius_index] = corners[0][radius_index];
        let mut axis = [0.0; 3];
        axis[axis_index] = (corners[0][axis_index] - corners[1][axis_index]).signum();
        let orientation = if signed_length.is_sign_negative() {
            -1.0
        } else {
            1.0
        } * if row.reversed { -1.0 } else { 1.0 };
        let mut ref_direction = [0.0; 3];
        ref_direction[diameter_index] =
            orientation * (corners[1][diameter_index] - corners[0][diameter_index]).signum();
        let candidate =
            PositionalCylinderFrame::new(origin, axis, ref_direction, radius, Some(length))?;
        if let Some(existing) = selected {
            if !positional_cylinder_frames_agree(existing, candidate) {
                return None;
            }
        } else {
            selected = Some(candidate);
        }
    }
    selected
}

fn is_axis_aligned_normal(normal: [f64; 3]) -> bool {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .any(|axis| crate::vecmath::dot(normal, axis).abs() >= 1.0 - EPS_DATUM_COORDINATE_AGREEMENT)
}

fn positional_plane(
    payload: &[u8],
    row: &SurfaceRow,
    row_end: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<ActiveDatumPlane> {
    let start = crate::surface::row_prefix::positional_body_start(payload, row)?;
    let body = payload.get(start..row_end)?;
    let (values, frame) = match plane_frames::positional(body) {
        Ok(result) => result,
        Err(reason) => {
            plane_frames::note(losses, row.id, row.offset, reason);
            return None;
        }
    };
    if let Some(record) = outline_plane(
        row.id,
        row.feature_id,
        values.get(4..)?.try_into().ok()?,
        row.offset,
        frame,
    ) {
        return Some(ActiveDatumPlane::AxisAligned(record));
    }
    if !is_axis_aligned_normal(frame.axis()) {
        return Some(ActiveDatumPlane::Tilted(plane_frames::StoredPlane {
            row: row.clone(),
            frame,
        }));
    }
    plane_frames::note(
        losses,
        row.id,
        row.offset,
        plane_frames::Refusal::FrameOutline,
    );
    None
}

fn outline_plane(
    id: u32,
    feature_id: u32,
    outline: [f64; 6],
    offset: usize,
    frame: crate::surface::PositionalFrame,
) -> Option<DatumPlaneRecord> {
    let [x0, y0, z0, x1, y1, z1] = outline;
    let mut axes = [(Axis::X, x0, x1), (Axis::Y, y0, y1), (Axis::Z, z0, z1)]
        .into_iter()
        .filter(|(_, a, b)| {
            (a - b).abs() <= EPS_DATUM_COORDINATE_AGREEMENT * a.abs().max(b.abs()).max(1.0)
        })
        .map(|(axis, _, _)| axis);
    let axis = axes.next().filter(|_| axes.next().is_none())?;
    let normal = DatumPlane::new(axis, 0.0)?.normal();
    (crate::vecmath::dot(frame.axis(), normal).abs() >= 1.0 - EPS_DATUM_COORDINATE_AGREEMENT)
        .then_some(())?;
    let [first, second] = [[x0, y0, z0], [x1, y1, z1]];
    let [u, v] = axis.complement().map(Axis::index);
    let mut record = DatumPlaneRecord::new(
        id,
        feature_id,
        DatumPlane::new(axis, first[axis.index()])?,
        second[axis.index()],
        [
            [Some(first[u]), Some(first[v])],
            [Some(second[u]), Some(second[v])],
        ],
        offset,
    )?;
    record.stored_frame = Some(frame);
    Some(record)
}

pub(crate) fn named_plane(
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<DatumPlaneRecord> {
    let marker = b"outline\0\xf9\x02\x03";
    let packed = crate::surface::packed_reading_chosen(payload);
    let (outline, id, feature_id) = (|| {
        let outline = find(payload, marker, 0)?;
        let id_marker = b"\xe0\x01geom_id\0";
        let id_at = cadmpeg_core::bytes::rfind_in(payload, id_marker, 0, outline)?;
        let id_start = id_at.checked_add(id_marker.len())?;
        let feature_marker = b"feat_id\0";
        let feature_at = cadmpeg_core::bytes::rfind_in(payload, feature_marker, 0, outline)?;
        let feature_field_start = feature_at.checked_sub(2)?;
        (payload.get(feature_field_start) == Some(&crate::psb::token::NAMED_RECORD))
            .then_some(())?;
        let outline_field_start = outline
            .checked_sub(2)
            .filter(|start| payload.get(*start) == Some(&crate::psb::token::NAMED_RECORD))
            .unwrap_or(outline);
        let (id, id_end) = named_row_identifier(payload, id_start, packed)?;
        (id_end <= feature_field_start).then_some(())?;
        let feature_start = feature_at.checked_add(feature_marker.len())?;
        let (feature_id, feature_end) = named_row_identifier(payload, feature_start, packed)?;
        (feature_end <= outline_field_start).then_some(())?;
        Some((outline, id, feature_id))
    })()?;
    let rows = crate::surface::counted_row_bounds(payload);
    let (index, (_, end)) = rows.iter().enumerate().find(|(_, (row, end))| {
        row.id == id && row.feature_id == feature_id && row.offset <= outline && outline < *end
    })?;
    let end = rows
        .get(index.checked_add(1)?)
        .map_or(*end, |(next, _)| (*end).min(next.offset));
    let payload = payload.get(..end)?;
    let envelope_label = b"\xe0\x02envlp\0\xf9\x02\x02";
    let start = cadmpeg_core::bytes::rfind_in(payload, envelope_label, 0, outline)?
        .checked_add(envelope_label.len())?;
    match plane_frames::named(payload, start) {
        Ok((values, frame)) => outline_plane(
            id,
            feature_id,
            values.get(4..)?.try_into().ok()?,
            outline,
            frame,
        ),
        Err(reason) => {
            plane_frames::note(losses, id, outline, reason);
            None
        }
    }
}

#[cfg(test)]
mod tests;
