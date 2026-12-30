// SPDX-License-Identifier: Apache-2.0
//! Surface namespace rows and prototype parameters.
//!
//! A [`SurfaceRow`] identifies a surface family and its feature, orientation,
//! boundary, and namespace links. A named prototype locates its adjacent first
//! positional instance.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod arrays;
pub(crate) mod bends;
pub(crate) mod cylinder_frame_readers;
pub(crate) mod fillet;
pub(crate) mod owners;
mod plane_rows;
pub(crate) mod revolution;
pub(crate) mod row_prefix;
mod ruled_arc_z;
pub(crate) mod spline_rows;

use std::ops::Range;

use crate::uniqueness::{all_equal, exactly_one};
use cadmpeg_core::bytes::{find_from as find, find_in};
use cadmpeg_core::decode::{bounded_len, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveAngle, PositiveLength};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::transform::Transform;

use crate::layout::type24_first_coordinate_bounded_round as type24_round;
use crate::layout::type24_segmented_first_coordinate_bounded_round as type24_seg;
use crate::psb::{self, compact_int};
use crate::scalar;
use crate::vecmath::{cross, dot, local_system_columns, local_system_lanes, normalize, sub};
use row_prefix::positional_body_start;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const EPS_CYLINDER_GEOMETRY_RELATIVE: f64 = 1.0e-9;
const EPS_CYLINDER_GEOMETRY_MIN: f64 = 1.0e-12;
const EPS_PLANE_FRAME_NONZERO: f64 = 1.0e-6;
const EPS_PLANE_FRAME_ZERO: f64 = 1.0e-9;
const EPS_PLANE_FRAME_SCALE: f64 = 1.0e-9;
const EPS_SURFACE_AGREEMENT: f64 = 1.0e-9;
const EPS_SURFACE_NONZERO: f64 = 1.0e-12;
const EPS_FRAME_AGREEMENT: f64 = 1.0e-10;
const EPS_AXIS_COMPONENT_NONZERO: f64 = 1.0e-9;
const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;
const EPS_SUPPORT_ORTHOGONALITY: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
    /// `geom_type = 0x22`.
    Plane,
    /// `geom_type = 0x24`.
    Cylinder,
    /// `geom_type = 0x25`.
    Cone,
    /// `geom_type = 0x26`: a torus when the prototype's `radius1` is
    /// nonzero, a sphere when `radius1 = 0` ([spec §3.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#33-torus-and-sphere-representation)).
    TorusOrSphere,
    /// `geom_type = 0x28`.
    Spline,
    /// `geom_type = 0x29`: fillet surface family.
    Fillet,
    /// `geom_type = 0x2b`: surface of revolution (`srf_rev`).
    Revolution,
    Extrusion(ExtrusionVariant),
}

impl SurfaceKind {
    pub(crate) fn same_family(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x22 => Some(Self::Plane),
            0x24 => Some(Self::Cylinder),
            0x25 => Some(Self::Cone),
            0x26 => Some(Self::TorusOrSphere),
            0x28 => Some(Self::Spline),
            0x29 => Some(Self::Fillet),
            0x2a => Some(Self::Extrusion(ExtrusionVariant::Linear)),
            0x2c => Some(Self::Extrusion(ExtrusionVariant::TabulatedCylinder)),
            _ => None,
        }
    }

    pub(crate) const fn canonical_type_byte(self) -> u8 {
        match self {
            Self::Plane => 0x22,
            Self::Cylinder => 0x24,
            Self::Cone => 0x25,
            Self::TorusOrSphere => 0x26,
            Self::Spline => 0x28,
            Self::Fillet => 0x29,
            Self::Revolution => 0x2b,
            Self::Extrusion(ExtrusionVariant::Linear) => 0x2a,
            Self::Extrusion(ExtrusionVariant::TabulatedCylinder) => 0x2c,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtrusionVariant {
    /// `geom_type = 0x2a`.
    Linear,
    /// `geom_type = 0x2c`.
    TabulatedCylinder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoundaryType {
    Code00,
    Code01,
    Code06,
    Code08,
    CodeF6,
}

impl BoundaryType {
    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x00 => Some(Self::Code00),
            0x01 => Some(Self::Code01),
            0x06 => Some(Self::Code06),
            0x08 => Some(Self::Code08),
            0xf6 => Some(Self::CodeF6),
            _ => None,
        }
    }

    pub(crate) const fn code(self) -> u8 {
        match self {
            Self::Code00 => 0x00,
            Self::Code01 => 0x01,
            Self::Code06 => 0x06,
            Self::Code08 => 0x08,
            Self::CodeF6 => 0xf6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceRow {
    pub(crate) id: u32,
    pub(crate) kind: SurfaceKind,
    pub(crate) feature_id: u32,
    /// `true` when the row's orientation byte is `0xf6` (reversed), `false`
    /// when it is `0x01` (as-stored orientation).
    pub(crate) reversed: bool,
    /// The row's `boundary_type` byte: one of `0x00`, `0x01`, `0x06`, `0x08`,
    /// or `0xf6`.
    pub(crate) boundary_type: BoundaryType,
    pub(crate) next_surface: u32,
    pub(crate) offset: usize,
}

pub(crate) fn unique_surface_row<'a>(
    rows: impl IntoIterator<Item = &'a SurfaceRow>,
    id: u32,
) -> Option<&'a SurfaceRow> {
    let mut matches = rows.into_iter().filter(|row| row.id == id);
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SurfacePrototypeFamily {
    Plane,
    Cylinder,
    Cone,
    Torus(TorusLabel),
    Spline(SplineLabel),
    Fillet(FilletLabel),
    Extrusion(ExtrusionLabel),
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TorusLabel {
    Torus,
    Sphere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplineLabel {
    Spline,
    Splsrf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilletLabel {
    Fillet,
    FilletSrf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtrusionLabel {
    SurfaceOfExtrusion,
    Extrusion,
    TabulatedCylinder,
    RuledSurface,
}

impl SurfacePrototypeFamily {
    fn from_known_name(name: &str) -> Option<Self> {
        match name {
            "plane" => Some(Self::Plane),
            "cylinder" => Some(Self::Cylinder),
            "cone" => Some(Self::Cone),
            "torus" => Some(Self::Torus(TorusLabel::Torus)),
            "sphere" => Some(Self::Torus(TorusLabel::Sphere)),
            "spline" => Some(Self::Spline(SplineLabel::Spline)),
            "splsrf" => Some(Self::Spline(SplineLabel::Splsrf)),
            "fillet" => Some(Self::Fillet(FilletLabel::Fillet)),
            "fillet_srf" => Some(Self::Fillet(FilletLabel::FilletSrf)),
            "surface_of_extrusion" => Some(Self::Extrusion(ExtrusionLabel::SurfaceOfExtrusion)),
            "extrusion" => Some(Self::Extrusion(ExtrusionLabel::Extrusion)),
            "tab_cyl" => Some(Self::Extrusion(ExtrusionLabel::TabulatedCylinder)),
            "ruled_srf" => Some(Self::Extrusion(ExtrusionLabel::RuledSurface)),
            _ => None,
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Plane => "plane",
            Self::Cylinder => "cylinder",
            Self::Cone => "cone",
            Self::Torus(TorusLabel::Torus) => "torus",
            Self::Torus(TorusLabel::Sphere) => "sphere",
            Self::Spline(SplineLabel::Spline) => "spline",
            Self::Spline(SplineLabel::Splsrf) => "splsrf",
            Self::Fillet(FilletLabel::Fillet) => "fillet",
            Self::Fillet(FilletLabel::FilletSrf) => "fillet_srf",
            Self::Extrusion(ExtrusionLabel::SurfaceOfExtrusion) => "surface_of_extrusion",
            Self::Extrusion(ExtrusionLabel::Extrusion) => "extrusion",
            Self::Extrusion(ExtrusionLabel::TabulatedCylinder) => "tab_cyl",
            Self::Extrusion(ExtrusionLabel::RuledSurface) => "ruled_srf",
            Self::Other(name) => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceNamedValue {
    Empty,
    CompactInt(u32),
    CompactIntArray(Vec<u32>),
    ContiguousEntityReferences(Vec<u32>),
    /// Dimensioned `f9` scalar body.
    ScalarArray(arrays::DimensionedScalars),
    CountedScalarArray(arrays::CountedScalars),
    ScalarSequence(Vec<f64>),
    Opaque(Vec<u8>),
}

pub(super) fn starts_with_cylinder_prototype(body: &[u8], offset: usize) -> bool {
    body.get(offset..)
        .is_some_and(|tail| tail.starts_with(b"\xe0\x00srf_prim_ptr(cylinder)\0"))
}

impl SurfaceNamedValue {
    pub(crate) fn local_system_slots(&self) -> Option<[f64; 12]> {
        let Self::ScalarArray(array) = self else {
            return None;
        };
        (array.dimensions() == 4 && array.count() == 3).then_some(())?;
        let values: &[Option<f64>; 12] = array.values().try_into().ok()?;
        let mut slots = [0.0; 12];
        for (slot, value) in slots.iter_mut().zip(values) {
            let value = (*value)?;
            value.is_finite().then_some(())?;
            *slot = value;
        }
        Some(slots)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceNamedParameter {
    pub(crate) name: String,
    pub(crate) value: SurfaceNamedValue,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
    pub(crate) value_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TabulatedCylinderDumArrayDirectrix {
    pub(crate) control_point_ids: [u32; 4],
    pub(crate) world_controls: [[f64; 3]; 4],
    pub(crate) sweep_axis: [f64; 3],
    pub(crate) knots: [f64; 8],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfacePrototypeRecord {
    pub(crate) family: SurfacePrototypeFamily,
    pub(crate) parameters: Vec<SurfaceNamedParameter>,
    pub(crate) offset: usize,
}

impl SurfacePrototypeRecord {
    pub(crate) fn field(&self, name: &str) -> Option<&SurfaceNamedParameter> {
        let mut fields = self.parameters.iter().filter(|field| field.name == name);
        let field = fields.next()?;
        fields.next().is_none().then_some(field)
    }

    pub(crate) fn tabulated_cylinder_cubic_knots(&self) -> Option<[f64; 8]> {
        let controls = self.tabulated_cylinder_control_point_ids()?;
        if controls
            .windows(2)
            .any(|pair| pair[0].checked_add(1) != Some(pair[1]))
            || self.field("type")?.value != SurfaceNamedValue::CompactInt(19)
            || self.field("degree")?.value != SurfaceNamedValue::CompactInt(3)
            || self.field("params")?.body.as_slice() != [0xf8, 8, 0x18, 0xe6, 0x0f, 0xe6]
        {
            return None;
        }
        Some([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
    }

    pub(crate) fn tabulated_cylinder_dum_array_directrix(
        &self,
    ) -> Option<TabulatedCylinderDumArrayDirectrix> {
        let knots = self.tabulated_cylinder_cubic_knots()?;
        let control_point_ids = self.tabulated_cylinder_control_point_ids()?;
        let local_system = self.field("local_sys")?.value.local_system_slots()?;
        let [row0, row1, row2, _] = local_system_lanes(local_system);
        let col0 = [row0[0], row1[0], row2[0]];
        let col1 = [row0[1], row1[1], row2[1]];
        let col2 = [row0[2], row1[2], row2[2]];
        if ![col0, col1, col2]
            .into_iter()
            .all(|axis| (dot(axis, axis) - 1.0).abs() <= EPS_PLANE_FRAME_ZERO)
            || dot(col0, col1).abs() > EPS_PLANE_FRAME_ZERO
            || cross(col0, col1)
                .into_iter()
                .zip(col2)
                .any(|(turned, stored)| (turned - stored).abs() > EPS_PLANE_FRAME_ZERO)
        {
            return None;
        }
        let transform = crate::vecmath::local_system_transform(local_system)?;
        let body = self.field("dum_array")?.body.as_slice();
        let mut view = cadmpeg_core::decode::View::over_retained(body);
        if view.u8()? != psb::token::ARRAY_OPEN {
            return None;
        }
        let (count, after_count) = compact_int(body, view.read_len())?;
        if count != 3 {
            return None;
        }
        view.seek(after_count)?;
        let mut local_controls = [[0.0_f64; 3]; 4];
        for slot in &mut local_controls[0] {
            let head = view.u8()?;
            *slot = scalar::frame_scalar(head, &mut view)?;
        }
        if view.u8()? != 0xf1 || view.u8()? != psb::token::ENTITY_REF {
            return None;
        }
        let (first_id, after_id) = compact_int(body, view.read_len())?;
        if first_id != control_point_ids[0] {
            return None;
        }
        view.seek(after_id)?;
        for control in &mut local_controls[1..] {
            if view.u8()? != 0xe2 {
                return None;
            }
            for slot in control {
                let head = view.u8()?;
                *slot = scalar::frame_scalar(head, &mut view)?;
            }
        }
        if view.read_len() != body.len() {
            return None;
        }
        let mut world_controls = [[0.0_f64; 3]; 4];
        for (world, local) in world_controls.iter_mut().zip(local_controls) {
            let point = transform.apply_point(Point3::from(local))?.get();
            *world = [point.x, point.y, point.z];
        }
        let sweep_axis = normalize(col2)?;
        Some(TabulatedCylinderDumArrayDirectrix {
            control_point_ids,
            world_controls,
            sweep_axis,
            knots,
        })
    }

    pub(crate) fn tabulated_cylinder_chart_origin(&self) -> Option<[f64; 3]> {
        if self.family != SurfacePrototypeFamily::Extrusion(ExtrusionLabel::TabulatedCylinder) {
            return None;
        }
        if let Some(slots) = self.field("local_sys")?.value.local_system_slots() {
            let [.., origin] = local_system_lanes(slots);
            return Some(origin);
        }
        let SurfaceNamedValue::ScalarArray(array) = &self.field("local_sys")?.value else {
            return None;
        };
        if array.dimensions() != 4 || array.count() != 3 {
            return None;
        }
        let values = array.values();
        let compact_chart = values[..7]
            .iter()
            .all(|value| value.is_some_and(|value| value == 0.0))
            && values[7..10]
                .iter()
                .all(|value| value.is_some_and(f64::is_finite))
            && values[10..12].iter().all(Option::is_none);
        compact_chart.then_some([values[7]?, values[8]?, values[9]?])
    }

    pub(crate) fn tabulated_cylinder_control_point_ids(&self) -> Option<[u32; 4]> {
        if self.family != SurfacePrototypeFamily::Extrusion(ExtrusionLabel::TabulatedCylinder) {
            return None;
        }
        let SurfaceNamedValue::ContiguousEntityReferences(entity_ids) =
            &self.field("c_pnts")?.value
        else {
            return None;
        };
        entity_ids.as_slice().try_into().ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceBodyBoundary {
    CompoundClose,
    NextRow,
    NamedRecord,
    SectionEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterRecord {
    pub(crate) surface_id: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) scalar_tokens: Vec<SurfaceParameterScalar>,
    pub(crate) opaque_spans: Vec<SurfaceParameterOpaqueSpan>,
    pub(crate) scalar_frames: Vec<SurfaceParameterScalarFrame>,
    pub(crate) carrier: SurfaceParameterCarrier,
    pub(crate) type26_minor_radius: InlineType26MinorRadius,
    pub(crate) boundary: SurfaceBodyBoundary,
    pub(crate) offset: usize,
    pub(crate) body_offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceParameterCarrier {
    Unresolved(SurfaceKind),
    WithheldConeOrigin { suffix_start: usize },
    RotationCylinderRefused,
    Resolved(InlineSurfaceCarrier),
    ResolvedFillet(Box<fillet::FilletSurfaceCarrier>),
    ResolvedRuled(Box<PositionalRuledArcZFrame>),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum InlineType26MinorRadius {
    #[default]
    Absent,
    Withheld,
    Unique {
        major: u64,
        minor: u64,
        start: usize,
        end: usize,
    },
}

impl InlineType26MinorRadius {
    fn observe(&mut self, major: f64, minor: f64, start: usize, end: usize) {
        let candidate = Self::Unique {
            major: major.to_bits(),
            minor: minor.to_bits(),
            start,
            end,
        };
        *self = match *self {
            Self::Absent => candidate,
            previous if previous == candidate => previous,
            _ => Self::Withheld,
        };
    }
}

#[derive(Debug, Clone, Copy)]
struct SplineReplayShape {
    tangent_conditions: [u32; 2],
    u_count: usize,
    v_count: usize,
    point_count: usize,
    u_derivative_count: usize,
    v_derivative_count: usize,
}

fn complete_spline_vector_count(prototype: &SurfacePrototypeRecord, name: &str) -> Option<usize> {
    let SurfaceNamedValue::ScalarArray(array) = &prototype.field(name)?.value else {
        return None;
    };
    (array.count() == 3).then_some(())?;
    let dimensions = usize::try_from(array.dimensions()).ok()?;
    let values = array.values();
    values
        .iter()
        .all(|value| value.is_some_and(f64::is_finite))
        .then_some(dimensions)
}

fn complete_spline_parameter_count(
    prototype: &SurfacePrototypeRecord,
    name: &str,
) -> Option<usize> {
    let SurfaceNamedValue::CountedScalarArray(array) = &prototype.field(name)?.value else {
        return None;
    };
    let count = usize::try_from(array.count()).ok()?;
    let values = array.values();
    (values.iter().all(|value| value.is_some_and(f64::is_finite))
        && values.windows(2).all(|pair| {
            pair[0]
                .zip(pair[1])
                .is_some_and(|(first, second)| first < second)
        }))
    .then_some(count)
}

fn spline_replay_shape(prototype: &SurfacePrototypeRecord) -> Option<SplineReplayShape> {
    matches!(prototype.family, SurfacePrototypeFamily::Spline(_)).then_some(())?;
    let SurfaceNamedValue::CompactIntArray(tangent_conditions) =
        &prototype.field("tan_cond")?.value
    else {
        return None;
    };
    let tangent_conditions: [u32; 2] = tangent_conditions.as_slice().try_into().ok()?;
    let u_count = complete_spline_parameter_count(prototype, "u_params")?;
    let v_count = complete_spline_parameter_count(prototype, "v_params")?;
    let point_count = u_count.checked_mul(v_count)?;
    let u_derivative_count = v_count.checked_mul(2)?;
    let v_derivative_count = u_count.checked_mul(2)?;
    (u_count >= 2
        && v_count >= 2
        && complete_spline_vector_count(prototype, "i_points")? == point_count
        && complete_spline_vector_count(prototype, "end_u_tangts")? == u_derivative_count
        && complete_spline_vector_count(prototype, "end_v_tangts")? == v_derivative_count
        && complete_spline_vector_count(prototype, "end_uv_deriv")? == 4)
        .then_some(SplineReplayShape {
            tangent_conditions,
            u_count,
            v_count,
            point_count,
            u_derivative_count,
            v_derivative_count,
        })
}

#[derive(Default)]
pub(crate) struct SplineReplayPrototypes {
    complete_bounds: Option<Vec<Range<usize>>>,
    complete_rows: Option<BTreeMap<usize, Option<spline_rows::SplineRow>>>,
}

/// The first positional instance of a prototype: the row before it in its frame
/// when that row has the prototype's kind, else the next row of that kind.
pub(crate) fn first_instance_row<'a>(
    rows: &'a [SurfaceRow],
    frame: &Range<usize>,
    prototype_offset: usize,
    kind: SurfaceKind,
) -> Option<&'a SurfaceRow> {
    rows_within(rows, &(frame.start..prototype_offset))
        .last()
        .filter(|row| row.kind == kind)
        .or_else(|| {
            rows_within(rows, &(prototype_offset.checked_add(1_usize)?..frame.end))
                .iter()
                .find(|row| row.kind == kind)
        })
}

/// The one spline prototype of a row's frame, when the row repeats its first
/// instance.
pub(crate) fn associated_spline_replay_prototype<'p>(
    payload: &[u8],
    rows: &[SurfaceRow],
    row: &SurfaceRow,
    prototypes: &'p [SurfacePrototypeRecord],
    replays: &mut SplineReplayPrototypes,
) -> Result<Option<&'p SurfacePrototypeRecord>, CodecError> {
    if row.kind != SurfaceKind::Spline {
        return Ok(None);
    }
    if replays.owns_row(payload, rows, row.offset)? {
        return Ok(None);
    }
    let complete_bounds = replays
        .complete_bounds
        .get_or_insert_with(|| complete_surface_array_bounds(payload));
    let Some(frame) = frame_containing(complete_bounds, row.offset, |span| span) else {
        return Ok(None);
    };
    Ok((|| {
        let prototype = exactly_one(prototypes.iter().filter(|prototype| {
            matches!(prototype.family, SurfacePrototypeFamily::Spline(_))
                && frame.contains(&prototype.offset)
        }))?;
        (row.offset > prototype.offset).then_some(())?;
        let first = first_instance_row(rows, frame, prototype.offset, SurfaceKind::Spline)?;
        (first.feature_id == row.feature_id && first.offset != row.offset).then_some(prototype)
    })())
}

/// The compound close of a positional spline body: the close of a complete row,
/// or the end of a body that replays its frame's prototype.
fn positional_spline_close(
    payload: &[u8],
    rows: &[SurfaceRow],
    row: &SurfaceRow,
    body: Range<usize>,
    prototypes: &[SurfacePrototypeRecord],
    replays: &mut SplineReplayPrototypes,
    cache: &scalar::ScalarCache,
) -> Result<Option<usize>, CodecError> {
    if let Some(close) = replays.positional_close(payload, rows, row, body.start)? {
        return Ok(Some(close));
    }
    let Some(prototype) =
        associated_spline_replay_prototype(payload, rows, row, prototypes, replays)?
    else {
        return Ok(None);
    };
    positional_spline_replay_body_end(payload, prototype, body.start, body.end, cache)
}

fn take_spline_scalars(body: &[u8], cursor: &mut usize, count: usize) -> Option<Vec<f64>> {
    let remaining = body.get(*cursor..)?;
    if count > remaining.len().checked_mul(3)? {
        return None;
    }
    let (values, consumed) = scalar::decode_spline_frame_scalar_slots_prefix(remaining, count)?;
    if count > 0 && consumed == 0 {
        return None;
    }
    *cursor = cursor.checked_add(consumed)?;
    Some(values)
}

fn spline_vectors(values: &[f64]) -> Option<Vec<[f64; 3]>> {
    if !values.len().is_multiple_of(3) {
        return None;
    }
    let mut vectors = Vec::new();
    for chunk in values.chunks_exact(3) {
        vectors.push([chunk[0], chunk[1], chunk[2]]);
    }
    Some(vectors)
}

fn take_spline_vectors(body: &[u8], cursor: &mut usize, count: usize) -> Option<Vec<[f64; 3]>> {
    let scalars = take_spline_scalars(body, cursor, count)?;
    spline_vectors(&scalars)
}

fn parse_positional_spline_replay(
    body: &[u8],
    prototype: &SurfacePrototypeRecord,
    cache: &scalar::ScalarCache,
) -> Result<Option<(crate::interpolation_grid::InterpolationGrid, usize)>, CodecError> {
    let Some(shape) = spline_replay_shape(prototype) else {
        return Ok(None);
    };
    let Some(envelope_close) = scalar_surface_body_compound_close(SurfaceKind::Spline, body, cache)
    else {
        return Ok(None);
    };
    let tangent_conditions = envelope_close
        .checked_add(1)
        .and_then(|start| psb::int_run(body, start, shape.tangent_conditions.len(), compact_int));
    let Some((_, mut cursor)) =
        tangent_conditions.filter(|(values, _)| *values == shape.tangent_conditions)
    else {
        return Ok(None);
    };

    let Some(point_count) = shape.point_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(points) = take_spline_vectors(body, &mut cursor, point_count) else {
        return Ok(None);
    };
    let Some(u_count) = shape.u_derivative_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(u_derivatives) = take_spline_vectors(body, &mut cursor, u_count) else {
        return Ok(None);
    };
    let Some(v_count) = shape.v_derivative_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(v_derivatives) = take_spline_vectors(body, &mut cursor, v_count) else {
        return Ok(None);
    };
    let Some(mixed_derivatives) = take_spline_vectors(body, &mut cursor, 12) else {
        return Ok(None);
    };
    let Some(u_parameters) = take_spline_scalars(body, &mut cursor, shape.u_count) else {
        return Ok(None);
    };
    let Some(v_parameters) = take_spline_scalars(body, &mut cursor, shape.v_count) else {
        return Ok(None);
    };
    let Ok(mixed_derivatives) = <[[f64; 3]; 4]>::try_from(mixed_derivatives) else {
        return Ok(None);
    };
    Ok(crate::interpolation_grid::InterpolationGrid::try_new(
        points,
        u_parameters,
        v_parameters,
        u_derivatives,
        v_derivatives,
        mixed_derivatives,
    )?
    .map(|grid| (grid, cursor)))
}

fn positional_spline_replay_body_end(
    payload: &[u8],
    prototype: &SurfacePrototypeRecord,
    body_start: usize,
    body_limit: usize,
    cache: &scalar::ScalarCache,
) -> Result<Option<usize>, CodecError> {
    let Some(body) = payload.get(body_start..body_limit) else {
        return Ok(None);
    };
    let Some((_, consumed)) = parse_positional_spline_replay(body, prototype, cache)? else {
        return Ok(None);
    };
    Ok((body.get(consumed) == Some(&psb::token::COMPOUND_CLOSE))
        .then(|| body_start.checked_add(consumed))
        .flatten())
}

pub(crate) fn decode_positional_spline_replay(
    body: &[u8],
    prototype: &SurfacePrototypeRecord,
    cache: &scalar::ScalarCache,
) -> Result<Option<crate::interpolation_grid::InterpolationGrid>, CodecError> {
    let Some((replay, consumed)) = parse_positional_spline_replay(body, prototype, cache)? else {
        return Ok(None);
    };
    Ok((consumed == body.len()).then_some(replay))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceContourRecord {
    pub(crate) surface_id: u32,
    pub(crate) chain_index: usize,
    pub(crate) curve_header_id: u32,
    pub(crate) trv: u8,
    pub(crate) parameter_envelope: [Option<f64>; 4],
    pub(crate) separator_reference: Option<u32>,
    /// Exact contour bytes from `curve_header_id` through its `e3` or `e1`
    /// close marker.
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
    pub(crate) envelope_offset: usize,
    pub(crate) surface_row_offset: usize,
}

pub(crate) fn unique_surface_parameter(
    records: &[SurfaceParameterRecord],
    surface_id: u32,
) -> Option<&SurfaceParameterRecord> {
    exactly_one(
        records
            .iter()
            .filter(|record| record.surface_id == surface_id),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TabulatedCylinderFrame {
    values: cadmpeg_ir::scalar::FiniteVector<6>,
    prefixes: [u8; 6],
}

impl TabulatedCylinderFrame {
    pub(crate) fn new(values: [f64; 6], prefixes: [u8; 6]) -> Option<Self> {
        Some(Self {
            values: cadmpeg_ir::scalar::FiniteVector::new(values)?,
            prefixes,
        })
    }

    pub(crate) fn values(&self) -> cadmpeg_ir::scalar::FiniteVector<6> {
        self.values
    }

    pub(crate) fn prefixes(&self) -> [u8; 6] {
        self.prefixes
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalFrame {
    origin: FinitePoint3,
    frame: OrthonormalFrame3,
}

impl PositionalFrame {
    pub(crate) fn new(origin: [f64; 3], axis: [f64; 3], ref_direction: [f64; 3]) -> Option<Self> {
        Some(Self {
            origin: FinitePoint3::new(Point3::from(origin))?,
            frame: OrthonormalFrame3::new(Vector3::from(axis), Vector3::from(ref_direction))?,
        })
    }

    pub(crate) fn with_reversed_axis(self) -> Self {
        let mut frame = self.frame;
        frame.reverse_axis();
        Self { frame, ..self }
    }

    pub(crate) fn origin(&self) -> [f64; 3] {
        let origin = self.origin.get();
        [origin.x, origin.y, origin.z]
    }
    pub(crate) fn axis(&self) -> [f64; 3] {
        (*self.frame.axis().as_raw()).into()
    }
    pub(crate) fn ref_direction(&self) -> [f64; 3] {
        (*self.frame.reference().as_raw()).into()
    }

    pub(crate) fn finite_origin(&self) -> FinitePoint3 {
        self.origin
    }
    pub(crate) fn orthonormal_frame(&self) -> OrthonormalFrame3 {
        self.frame
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalCylinderFrame {
    parameter_bounds: Option<[[f64; 2]; 2]>,
    frame: PositionalFrame,
    radius: PositiveLength,
    length: Option<PositiveLength>,
    origin_at_midpoint: bool,
}

impl PositionalCylinderFrame {
    pub(crate) fn new(
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
        radius: f64,
        length: Option<f64>,
    ) -> Option<Self> {
        let length = match length {
            Some(length) => Some(PositiveLength::new(length)?),
            None => None,
        };
        let radius = PositiveLength::new(radius)?;
        Self::with_admitted_dimensions(origin, axis, ref_direction, radius, length)
    }
    pub(crate) fn carrier(&self) -> CylinderSurface {
        CylinderSurface::new(
            self.frame.finite_origin(),
            self.frame.orthonormal_frame(),
            self.radius,
        )
    }

    pub(crate) fn with_admitted_dimensions(
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
        radius: PositiveLength,
        length: Option<PositiveLength>,
    ) -> Option<Self> {
        Some(Self {
            parameter_bounds: None,
            frame: PositionalFrame::new(origin, axis, ref_direction)?,
            radius,
            length,
            origin_at_midpoint: false,
        })
    }
    pub(crate) fn with_midpoint_origin(mut self) -> Self {
        self.origin_at_midpoint = true;
        self
    }
    pub(crate) fn origin_at_midpoint(&self) -> bool {
        self.origin_at_midpoint
    }
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    pub(crate) fn parameter_bounds(&self) -> Option<[[f64; 2]; 2]> {
        self.parameter_bounds
    }
    pub(crate) fn radius(&self) -> PositiveLength {
        self.radius
    }
    pub(crate) fn length(&self) -> Option<PositiveLength> {
        self.length
    }

    fn patch_box(&self, [angular, axial]: [[f64; 2]; 2]) -> [[f64; 2]; 3] {
        let origin = self.frame.origin();
        let axis = self.frame.axis();
        let u = self.frame.ref_direction();
        let v = cross(axis, u);
        let radius = self.radius.get();
        std::array::from_fn(|i| {
            let (least, greatest) = arc_extreme_angles(u[i], v[i], angular)
                .map(|angle| radius * (u[i] * angle.cos() + v[i] * angle.sin()))
                .fold(
                    (f64::INFINITY, f64::NEG_INFINITY),
                    |(least, greatest), at| (least.min(at), greatest.max(at)),
                );
            let heights = axial.map(|height| axis[i] * height);
            [
                origin[i] + least + heights[0].min(heights[1]),
                origin[i] + greatest + heights[0].max(heights[1]),
            ]
        })
    }

    pub(super) fn patch_box_intervals(
        &self,
        bounds: [[f64; 2]; 2],
        corners: [[f64; 3]; 2],
    ) -> Option<[[[f64; 2]; 2]; 3]> {
        let boxes = self.patch_box(bounds);
        boxes
            .iter()
            .flatten()
            .all(|v| v.is_finite())
            .then_some(())?;
        Some(std::array::from_fn(|i| {
            let [a, b] = [corners[0][i], corners[1][i]];
            [[a.min(b), a.max(b)], boxes[i]]
        }))
    }
}

pub(super) fn angular_interval_valid(bounds: [f64; 2]) -> bool {
    let span = bounds[1] - bounds[0];
    span > 0.0 && span <= std::f64::consts::TAU + EPS_INLINE_WITNESS
}

impl PositionalCylinderFrame {
    pub(super) fn patch_box_matches_exactly(
        &self,
        bounds: [[f64; 2]; 2],
        corners: [[f64; 3]; 2],
        tol: f64,
    ) -> bool {
        self.patch_box_intervals(bounds, corners)
            .is_some_and(|axes| {
                axes.into_iter().all(|[stored, computed]| {
                    (stored[0] - computed[0]).abs() <= tol && (stored[1] - computed[1]).abs() <= tol
                })
            })
    }
}

/// How far a stored axis interval extends outside a computed interval.
/// Returns `None` when either end lies outside by more than `outside_tolerance`.
pub(super) fn box_interval_excess(
    stored: [f64; 2],
    computed: [f64; 2],
    outside_tolerance: f64,
) -> Option<[f64; 2]> {
    let low_excess = stored[0] - computed[0];
    let high_excess = computed[1] - stored[1];
    (low_excess >= -outside_tolerance && high_excess >= -outside_tolerance)
        .then_some([low_excess, high_excess])
}

fn arc_extreme_angles(u: f64, v: f64, bounds: [f64; 2]) -> impl Iterator<Item = f64> {
    let lower = f64::rem_euclid(bounds[0], std::f64::consts::TAU);
    let upper = lower + bounds[1] - bounds[0];
    let extreme = v.atan2(u);
    let turning = [extreme, extreme + std::f64::consts::PI]
        .map(|angle| lower + f64::rem_euclid(angle - lower, std::f64::consts::TAU))
        .into_iter()
        .filter(move |angle| *angle <= upper + EPS_INLINE_WITNESS);
    [lower, upper].into_iter().chain(turning)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalConeFrame {
    frame: PositionalFrame,
    half_angle: ApexConeHalfAngle,
}

impl PositionalConeFrame {
    pub(crate) fn new(
        apex: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
        half_angle: ApexConeHalfAngle,
    ) -> Option<Self> {
        Some(Self {
            frame: PositionalFrame::new(apex, axis, ref_direction)?,
            half_angle,
        })
    }
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    pub(crate) fn half_angle(&self) -> ApexConeHalfAngle {
        self.half_angle
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalTorusFrame {
    frame: PositionalFrame,
    major_radius: NonNegativeLength,
    minor_radius: PositiveLength,
}

impl PositionalTorusFrame {
    pub(crate) fn new(
        center: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
        major_radius: f64,
        minor_radius: f64,
    ) -> Option<Self> {
        Some(Self {
            frame: PositionalFrame::new(center, axis, ref_direction)?,
            major_radius: NonNegativeLength::new(major_radius)?,
            minor_radius: PositiveLength::new(minor_radius)?,
        })
    }
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    pub(crate) fn major_radius(&self) -> NonNegativeLength {
        self.major_radius
    }
    pub(crate) fn minor_radius(&self) -> PositiveLength {
        self.minor_radius
    }
}

/// One circular `arc_z` rail decoded from a `ruled_srf` (`0x2a`) row
/// and placed in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalRuledArcZRail {
    pub(crate) center: FinitePoint3,
    pub(crate) axis: UnitVector3,
    pub(crate) ref_direction: UnitVector3,
    pub(crate) radius: PositiveLength,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
    pub(crate) end_bound_assumed: bool,
}

/// One straight rail in traversal order, placed in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalRuledLineRail {
    pub(crate) start: FinitePoint3,
    pub(crate) end: FinitePoint3,
}

/// A rail of a `ruled_srf` row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PositionalRuledRail {
    ArcZ(PositionalRuledArcZRail),
    Line(PositionalRuledLineRail),
}

impl PositionalRuledRail {
    pub(crate) fn arc_z(&self) -> Option<&PositionalRuledArcZRail> {
        match self {
            Self::ArcZ(rail) => Some(rail),
            Self::Line(_) => None,
        }
    }
}

/// Complete model-space carrier with at least one `arc_z` rail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalRuledArcZFrame {
    pub(crate) height: f64,
    pub(crate) first: PositionalRuledRail,
    pub(crate) second: PositionalRuledRail,
}

impl PositionalRuledArcZFrame {
    pub(crate) fn parameter_range(&self) -> Option<[f64; 2]> {
        let range = |rail: &PositionalRuledRail| rail.arc_z().map(|arc| [arc.t0, arc.t1]);
        match (range(&self.first), range(&self.second)) {
            (Some(first), Some(second)) => (first == second).then_some(first),
            (Some(range), None) | (None, Some(range)) => Some(range),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TorusOutlineFrame {
    pub(crate) values: [f64; 6],
    pub(crate) selector: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type26FiveCoordinateEnvelope {
    pub(crate) values: [f64; 5],
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type26SplitCoordinateEnvelope {
    pub(crate) values: [f64; 4],
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TorusRadiusOverrides {
    pub(crate) radius1: f64,
    pub(crate) radius2: f64,
    pub(crate) radius2_encoding: TorusRadius2Encoding,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TorusRadius2Encoding {
    Direct,
    OuterRingDifference,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConeHalfAngleOverride {
    pub(crate) radians: ApexConeHalfAngle,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy)]
struct ConeHalfAngleLayout {
    value: ApexConeHalfAngle,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy)]
struct TorusRadiusOverrideLayout {
    overrides: TorusRadiusOverrides,
    radius2_start: usize,
    radius2_end: usize,
    radius1_start: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type24RoundEnvelope {
    pub(crate) diameter: f64,
    pub(crate) extent_endpoints: [[f64; 3]; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type24RoundEdgeEnvelope {
    pub(crate) parameter_interval: [f64; 2],
    pub(crate) vertices: [[f64; 3]; 2],
    pub(crate) generated_entity_reference: Option<u32>,
}

fn perpendicular_round_edge_radius(envelope: Type24RoundEdgeEnvelope) -> Option<f64> {
    let delta = std::array::from_fn::<_, 3, _>(|axis| {
        envelope.vertices[1][axis] - envelope.vertices[0][axis]
    });
    let scale = envelope
        .vertices
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let mut pairs = [(0_usize, 1_usize), (0_usize, 2_usize), (1_usize, 2_usize)]
        .into_iter()
        .filter(|(first, second)| {
            delta[*first].abs() > EPS_CYLINDER_GEOMETRY_MIN * scale
                && (delta[*first].abs() - delta[*second].abs()).abs()
                    <= EPS_CYLINDER_GEOMETRY_RELATIVE * scale
        });
    let (first, second) = pairs.next()?;
    pairs.next().is_none().then_some(())?;
    Some(f64::midpoint(delta[first].abs(), delta[second].abs()))
}

/// One contiguous positional scalar frame with no intervening bytes.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(crate) struct SurfaceParameterScalarFrame {
    /// Byte offset relative to the start of the parameter body.
    pub(crate) offset: usize,
    /// Ordered scalar tokens occupying the frame.
    pub(crate) slots: Vec<SurfaceParameterScalar>,
}

impl SurfaceParameterScalarFrame {
    /// The body offset after the last slot.
    fn end(&self) -> Option<usize> {
        self.slots
            .last()
            .map_or(Some(self.offset), SurfaceParameterScalar::end)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterOpaqueSpan {
    pub(crate) raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    pub(crate) offset: usize,
}

impl serde::Serialize for SurfaceParameterOpaqueSpan {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut wire = serializer.serialize_struct("SurfaceParameterOpaqueSpan", 3)?;
        wire.serialize_field("raw", &self.raw)?;
        wire.serialize_field("offset", &self.offset)?;
        wire.serialize_field("length", &self.raw.len())?;
        wire.end()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterScalar {
    pub(crate) value: Option<f64>,
    pub(crate) raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    pub(crate) offset: usize,
}

impl SurfaceParameterScalar {
    /// The body offset after the token.
    fn end(&self) -> Option<usize> {
        self.offset.checked_add(self.raw.len())
    }
}

fn six_finite_scalar_values(slots: &[SurfaceParameterScalar]) -> Option<[f64; 6]> {
    let [first_x, first_y, first_z, second_x, second_y, second_z] = slots else {
        return None;
    };
    let values = [
        first_x.value?,
        first_y.value?,
        first_z.value?,
        second_x.value?,
        second_y.value?,
        second_z.value?,
    ];
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

impl serde::Serialize for SurfaceParameterScalar {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut wire = serializer.serialize_struct("SurfaceParameterScalar", 4)?;
        wire.serialize_field("value", &self.value)?;
        wire.serialize_field("raw", &self.raw)?;
        wire.serialize_field("offset", &self.offset)?;
        wire.serialize_field("length", &self.raw.len())?;
        wire.end()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineExtrusionFrame {
    pub(crate) direction: [f64; 3],
    pub(crate) directrix: [[f64; 3]; 2],
}

const TYPE26_COORDINATES_START: usize = 19;

/// Whether the control field that precedes the direct and the split outline
/// coordinates of a type-26 body follows its first eight bytes.
fn has_type26_coordinate_control(body: &[u8]) -> bool {
    body.get(8..TYPE26_COORDINATES_START)
        == Some(&[
            0x18, 0x94, 0x3f, 0x02, 0x70, 0x16, 0xbe, 0xfc, 0x00, 0x12, 0x20,
        ])
}

impl LineExtrusionFrame {
    /// The directrix direction and the unit normal of the swept plane, when
    /// the directrix and the sweep span a plane.
    pub(crate) fn plane_axes(&self) -> Option<[[f64; 3]; 2]> {
        let u_axis = normalize(sub(self.directrix[1], self.directrix[0]))?;
        let normal = cross(u_axis, normalize(self.direction)?);
        (dot(normal, normal).sqrt() > EPS_AXIS_ALIGNMENT).then_some(())?;
        Some([u_axis, normalize(normal)?])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabulatedCylinderCurveReplay {
    pub(crate) body: Vec<u8>,
    pub(crate) surface_id: u32,
    pub(crate) curve_id: u32,
    pub(crate) curve_type: u8,
    pub(crate) flip: u8,
    pub(crate) tangent_condition: u8,
    pub(crate) degree: u8,
    pub(crate) parameter_body: Vec<u8>,
    pub(crate) control_point_ids: [u32; 4],
    pub(crate) successor_reference: u32,
    pub(crate) control_point_bodies: [cadmpeg_ir::native::bytes::NativeBytes; 4],
    pub(crate) control_points: [Option<[f64; 2]>; 4],
    pub(crate) terminal_reference: u32,
    pub(crate) offset: usize,
    pub(crate) surface_row_offset: usize,
}

impl SurfaceParameterRecord {
    pub(crate) fn unresolved_cone_origin_suffix(&self) -> Option<std::ops::Range<usize>> {
        match self.carrier {
            SurfaceParameterCarrier::WithheldConeOrigin { suffix_start } => {
                Some(suffix_start..self.body.len())
            }
            _ => None,
        }
    }

    pub(crate) fn withhold_unresolved_cone_origin(
        &mut self,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let Some(suffix) = self.unresolved_cone_origin_suffix() else {
            return Ok(false);
        };
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(self.body.len()),
            "retain unresolved cone origin suffix",
        )?;
        self.scalar_tokens
            .retain(|token| token.end().is_some_and(|end| end <= suffix.start));
        self.scalar_frames = scalar_frames(&self.scalar_tokens);
        self.opaque_spans = opaque_spans(&self.body, &self.scalar_tokens);
        Ok(true)
    }

    pub(crate) fn kind(&self) -> SurfaceKind {
        match &self.carrier {
            SurfaceParameterCarrier::Unresolved(kind) => *kind,
            SurfaceParameterCarrier::WithheldConeOrigin { .. } => SurfaceKind::Cone,
            SurfaceParameterCarrier::RotationCylinderRefused => SurfaceKind::Cylinder,
            SurfaceParameterCarrier::Resolved(carrier) => match carrier {
                InlineSurfaceCarrier::Cylinder { .. } | InlineSurfaceCarrier::CylinderBounds(_) => {
                    SurfaceKind::Cylinder
                }
                InlineSurfaceCarrier::Cone(_) => SurfaceKind::Cone,
                InlineSurfaceCarrier::Torus(_) => SurfaceKind::TorusOrSphere,
                InlineSurfaceCarrier::Tabulated { variant, .. } => SurfaceKind::Extrusion(*variant),
            },
            SurfaceParameterCarrier::ResolvedFillet(_) => SurfaceKind::Fillet,
            SurfaceParameterCarrier::ResolvedRuled(_) => {
                SurfaceKind::Extrusion(ExtrusionVariant::Linear)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn scalar_values(&self) -> Vec<f64> {
        self.scalar_tokens
            .iter()
            .filter_map(|token| token.value)
            .collect()
    }

    pub(crate) fn rotation_cylinder_refused(&self) -> bool {
        matches!(
            self.carrier,
            SurfaceParameterCarrier::RotationCylinderRefused
        )
    }

    pub(crate) fn positional_cylinder_frame(&self) -> Option<PositionalCylinderFrame> {
        match self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Cylinder { frame, .. }) => {
                Some(frame)
            }
            _ => None,
        }
    }

    pub(crate) fn split_cylinder_outline_bounds(&self) -> Option<[[f64; 2]; 2]> {
        match self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Cylinder {
                split_bounds,
                ..
            }) => split_bounds,
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::CylinderBounds(bounds)) => {
                Some(bounds)
            }
            _ => None,
        }
    }

    pub(crate) fn positional_cone_frame(&self) -> Option<PositionalConeFrame> {
        match self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Cone(frame)) => Some(frame),
            _ => None,
        }
    }

    pub(crate) fn positional_torus_frame(&self) -> Option<PositionalTorusFrame> {
        match self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Torus(frame)) => Some(frame),
            _ => None,
        }
    }

    pub(crate) fn tabulated_cylinder_frame(&self) -> Option<TabulatedCylinderFrame> {
        match self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Tabulated {
                frame, ..
            }) => Some(frame),
            _ => None,
        }
    }

    pub(crate) fn positional_fillet_carrier(&self) -> Option<&fillet::FilletSurfaceCarrier> {
        match &self.carrier {
            SurfaceParameterCarrier::ResolvedFillet(carrier) => Some(carrier),
            _ => None,
        }
    }

    pub(crate) fn ruled_arc_z_frame(&self) -> Option<PositionalRuledArcZFrame> {
        match &self.carrier {
            SurfaceParameterCarrier::ResolvedRuled(frame) => Some(**frame),
            _ => None,
        }
    }

    pub(crate) fn has_inline_non_plane_envelope(&self) -> bool {
        let Some(envelope_close) = self
            .body
            .iter()
            .position(|byte| *byte == psb::token::COMPOUND_CLOSE)
        else {
            return false;
        };
        let mut close_count = 0_usize;
        for byte in &self.body {
            if *byte == psb::token::COMPOUND_CLOSE {
                let Some(next) = close_count.checked_add(1_usize) else {
                    return false;
                };
                close_count = next;
            }
        }
        close_count == 1
            && self.body[..envelope_close].contains(&0x12)
            && envelope_close
                .checked_add(1_usize)
                .is_some_and(|next| self.body.len() > next)
    }

    pub(crate) fn has_inline_non_plane_local_system_suffix(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let kind = self.kind();
        if !matches!(
            kind,
            SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::TorusOrSphere
        ) {
            return Ok(false);
        }
        let cache = scalar::ScalarCache::default();
        let mut local_starts = vec![0_usize];
        for (offset, byte) in self.body.iter().enumerate() {
            if *byte == psb::token::COMPOUND_CLOSE {
                let next = offset
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("surface local system offset overflow"))?;
                local_starts.push(next);
            }
        }
        for local_start in local_starts {
            let Some(local) = self.body.get(local_start..) else {
                continue;
            };
            let found = inline_readings(ctx, kind, local, &cache, |end| end == local.len())?;
            if found.withheld_cone_end.is_some() || !found.readings.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[must_use]
    pub(crate) fn cone_half_angle_override(&self) -> Option<ConeHalfAngleOverride> {
        let kind = self.kind();
        if kind != SurfaceKind::Cone {
            return None;
        }
        let layout = terminal_cone_half_angle_layout(&self.body)?;
        Some(ConeHalfAngleOverride {
            radians: layout.value,
            offset: layout.start,
        })
    }

    #[must_use]
    pub(crate) fn torus_radius_overrides(&self) -> Option<TorusRadiusOverrides> {
        let kind = self.kind();
        if kind != SurfaceKind::TorusOrSphere {
            return None;
        }
        torus_radius_override_layout(&self.body).map(|layout| layout.overrides)
    }

    #[must_use]
    pub(crate) fn type26_replayed_minor_radius(&self, prototype_minor_radius: f64) -> Option<f64> {
        let kind = self.kind();
        (kind == SurfaceKind::TorusOrSphere
            && self.torus_radius_overrides().is_none()
            && prototype_minor_radius.is_finite()
            && prototype_minor_radius > 0.0)
            .then_some(())?;
        match self.type26_minor_radius {
            InlineType26MinorRadius::Unique { minor, .. } => {
                return (minor == prototype_minor_radius.to_bits())
                    .then_some(f64::from_bits(minor));
            }
            InlineType26MinorRadius::Withheld => return None,
            InlineType26MinorRadius::Absent => {}
        }
        if let Some(frame) = self.positional_torus_frame() {
            let minor = frame.minor_radius().get();
            if minor.to_bits() == prototype_minor_radius.to_bits() {
                return Some(minor);
            }
        }
        let frame = self.terminal_scalar_frame()?;
        let slot = frame.slots.last()?;
        let value = slot.value?;
        (slot.end() == Some(self.body.len()) && value.to_bits() == prototype_minor_radius.to_bits())
            .then_some(value)
    }

    #[must_use]
    pub(crate) fn torus_outline_frame(&self) -> Option<TorusOutlineFrame> {
        let kind = self.kind();
        if kind != SurfaceKind::TorusOrSphere {
            return None;
        }
        let mut markers = torus_outline_markers(&self.body);
        let (marker, after_selector, selector) = markers.next()?;
        markers.next().is_none().then_some(())?;
        let mut slots = self
            .scalar_tokens
            .iter()
            .filter(|slot| slot.offset >= after_selector);
        let selected = [
            slots.next()?,
            slots.next()?,
            slots.next()?,
            slots.next()?,
            slots.next()?,
            slots.next()?,
        ];
        slots.next().is_none().then_some(())?;
        let mut cursor = after_selector;
        for slot in selected {
            (slot.offset == cursor).then_some(())?;
            cursor = slot.end()?;
        }
        (cursor == self.body.len()).then_some(())?;
        let [a0, a1, a2, b0, b1, b2] = selected;
        let values = [
            a0.value?, a1.value?, a2.value?, b0.value?, b1.value?, b2.value?,
        ];
        values
            .iter()
            .all(|value| value.is_finite())
            .then_some(TorusOutlineFrame {
                values,
                selector,
                offset: marker,
            })
    }

    #[must_use]
    pub(crate) fn type26_five_coordinate_envelope(&self) -> Option<Type26FiveCoordinateEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::TorusOrSphere).then_some(())?;
        if self.body.ends_with(&[0xf7, 0x1c]) {
            let frame_end = self.body.len().checked_sub(2)?;
            if let Some(frame) = self.scalar_frames.last() {
                if let (
                    Ok([coordinate0, coordinate1, coordinate2, coordinate3, coordinate4]),
                    true,
                ) = (
                    <&[SurfaceParameterScalar; 5]>::try_from(frame.slots.as_slice()),
                    frame.end() == Some(frame_end),
                ) {
                    let values = [
                        coordinate0.value?,
                        coordinate1.value?,
                        coordinate2.value?,
                        coordinate3.value?,
                        coordinate4.value?,
                    ];
                    return values.iter().all(|value| value.is_finite()).then_some(
                        Type26FiveCoordinateEnvelope {
                            values,
                            offset: frame.offset,
                        },
                    );
                }
            }
            if let [.., first, second] = self.scalar_frames.as_slice() {
                if let (
                    Some([coordinate0, coordinate1, coordinate2]),
                    Ok([coordinate3, coordinate4]),
                    true,
                ) = (
                    first.slots.last_chunk::<3>(),
                    <&[SurfaceParameterScalar; 2]>::try_from(second.slots.as_slice()),
                    first
                        .end()
                        .zip(second.end())
                        .is_some_and(|(first_end, second_end)| {
                            first_end < second.offset && second_end == frame_end
                        }),
                ) {
                    let values = [
                        coordinate0.value?,
                        coordinate1.value?,
                        coordinate2.value?,
                        coordinate3.value?,
                        coordinate4.value?,
                    ];
                    return values.iter().all(|value| value.is_finite()).then_some(
                        Type26FiveCoordinateEnvelope {
                            values,
                            offset: coordinate0.offset,
                        },
                    );
                }
            }
        }
        let (frame_offset, leading_count, terminator, tail) =
            if self.body.starts_with(&[0x18, 0x18, 0x01, 0x11]) {
                (4, 1, 0x18, Some(1))
            } else if has_type26_coordinate_control(&self.body) {
                (TYPE26_COORDINATES_START, 0, 0x21, None)
            } else {
                return None;
            };
        let mut frames = self
            .scalar_frames
            .iter()
            .filter(|frame| frame.offset == frame_offset);
        let frame = frames.next()?;
        frames.next().is_none().then_some(())?;
        let slots = frame.slots.get(leading_count..)?;
        let [a1, a2, b0, b1, b2] = slots else {
            return None;
        };
        let end = frame.end()?;
        (self.body.get(end) == Some(&terminator)
            && tail.is_none_or(|tail| end.checked_add(tail) == Some(self.body.len())))
        .then_some(())?;
        let values = [a1.value?, a2.value?, b0.value?, b1.value?, b2.value?];
        values
            .iter()
            .all(|value| value.is_finite())
            .then_some(Type26FiveCoordinateEnvelope {
                values,
                offset: a1.offset,
            })
    }

    #[must_use]
    pub(crate) fn type26_split_coordinate_envelope(&self) -> Option<Type26SplitCoordinateEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::TorusOrSphere && has_type26_coordinate_control(&self.body))
            .then_some(())?;
        let pair_at = |offset| {
            let (first, next) = scalar::decode(&self.body, offset)?;
            let (second, end) = scalar::decode(&self.body, next)?;
            (first.is_finite() && second.is_finite()).then_some(([first, second], end))
        };
        let ([a1, a2], separator) = pair_at(TYPE26_COORDINATES_START)?;
        (self.body.get(separator) == Some(&0x3a)).then_some(())?;
        let ([b1, b2], end) = pair_at(separator.checked_add(7_usize)?)?;
        (end == self.body.len()).then_some(())?;
        Some(Type26SplitCoordinateEnvelope {
            values: [a1, a2, b1, b2],
            offset: TYPE26_COORDINATES_START,
        })
    }

    #[must_use]
    fn type24_round_radius(&self) -> Option<f64> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        self.type24_scalar_frame_round_layout()
            .or_else(|| self.type24_split_coordinate_round_layout())
            .map(|layout| 0.5 * layout.diameter)
            .or_else(|| {
                (self.is_type24_first_coordinate_round_body()
                    || self.is_type24_segmented_first_coordinate_round_body())
                .then_some(())?;
                self.positional_cylinder_frame()
                    .map(|frame| frame.radius.get())
            })
            .or_else(|| {
                self.type24_held_coordinate_round_frame()
                    .map(|frame| frame.radius.get())
            })
            .or_else(|| self.type24_terminal_round_radius())
    }

    #[must_use]
    pub(crate) fn type24_generated_round_radius(&self) -> Option<f64> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        let axial_candidates = self.type24_axial_interval_corner_candidates();
        if let Some(first) = axial_candidates
            .as_ref()
            .and_then(|candidates| candidates.first())
        {
            return Some(first.radius.get());
        }
        if let Some(envelope) = self.type24_round_edge_envelope() {
            return perpendicular_round_edge_radius(envelope);
        }
        self.type24_round_radius()
    }

    fn type24_terminal_round_radius(&self) -> Option<f64> {
        let terminal_end = self
            .body
            .strip_suffix(&[0xf7, 0x17])
            .map_or(self.body.len(), <[u8]>::len);
        let terminal = self.scalar_tokens.last()?;
        (terminal.end() == Some(terminal_end)).then_some(())?;
        (terminal.raw.len() == 7
            && terminal
                .raw
                .first()
                .is_some_and(|prefix| matches!(prefix, 0x53..=0xa3)))
        .then_some(())?;
        let radius = terminal.value?;
        (radius.is_finite() && radius > 0.0).then_some(radius)
    }

    #[must_use]
    pub(crate) fn type24_scalar_frame_round_envelope(&self) -> Option<Type24RoundEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        self.type24_scalar_frame_round_layout()
    }

    #[must_use]
    pub(crate) fn type24_terminal_corner_envelope(&self) -> Option<[[f64; 3]; 2]> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder && self.boundary == SurfaceBodyBoundary::CompoundClose)
            .then_some(())?;
        let terminal = self.scalar_frames.last()?;
        if self.terminal_scalar_frame_has_owned_end(terminal).is_none() {
            (self.body.get(terminal.end()?..) == Some(&[0xf7, 0x17][..])).then_some(())?;
        }
        let corners = terminal.slots.get(terminal.slots.len().checked_sub(6)?..)?;
        let values = six_finite_scalar_values(corners)?;
        Some([*values.first_chunk::<3>()?, *values.last_chunk::<3>()?])
    }

    #[must_use]
    pub(crate) fn selector_corner_interval_cylinder_frame(
        &self,
    ) -> Option<PositionalCylinderFrame> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        let frame = cylinder_frame_readers::decode_selector_corner_interval_cylinder_frame(
            &self.body,
            &scalar::ScalarCache::default(),
        )?;
        self.positional_cylinder_frame()
            .is_some_and(|stored| {
                cylinder_frame_readers::positional_cylinder_frames_agree(stored, frame)
            })
            .then_some(frame)
    }

    #[must_use]
    pub(crate) fn type24_axial_interval_corner_candidates(
        &self,
    ) -> Option<[PositionalCylinderFrame; 4]> {
        let kind = self.kind();
        if kind != SurfaceKind::Cylinder {
            return None;
        }
        cylinder_frame_readers::decode_type24_axial_interval_corner_candidates(
            &self.body,
            &scalar::ScalarCache::default(),
        )
    }

    #[must_use]
    pub(crate) fn type24_round_edge_envelope(&self) -> Option<Type24RoundEdgeEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        let cache = scalar::ScalarCache::default();
        let start = type24_round_edge_shell_end(&self.body, &cache)?;
        let (first_parameter, mut cursor) =
            scalar::decode_round_edge_coordinate(&self.body, start, &cache)?;
        cursor = type24_round_edge_separator_end(&self.body, cursor, &cache)?;
        let (second_parameter, next) =
            scalar::decode_round_edge_coordinate(&self.body, cursor, &cache)?;
        cursor = next;
        let mut values = [0.0; 6];
        for value in &mut values {
            let (decoded, next) = scalar::decode_round_edge_coordinate(&self.body, cursor, &cache)?;
            *value = decoded;
            cursor = next;
        }
        let close = psb::skip_entity_ref(&self.body, cursor)?;
        let generated_entity_reference = psb::entity_ref(&self.body, cursor).map(|(id, _)| id);
        let valid_end =
            close == self.body.len() || self.body.get(close) == Some(&psb::token::COMPOUND_CLOSE);
        valid_end.then_some(())?;
        let [first_x, first_y, first_z, second_x, second_y, second_z] = values;
        let values = [
            first_parameter,
            second_parameter,
            first_x,
            first_y,
            first_z,
            second_x,
            second_y,
            second_z,
        ];
        values.iter().all(|value| value.is_finite()).then_some(())?;
        Some(Type24RoundEdgeEnvelope {
            parameter_interval: [first_parameter, second_parameter],
            vertices: [[first_x, first_y, first_z], [second_x, second_y, second_z]],
            generated_entity_reference,
        })
    }

    fn type24_round_frame(&self, cache: &scalar::ScalarCache) -> Option<PositionalCylinderFrame> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        self.repeated_diameter_type24_round_frame(cache)
            .or_else(|| self.type24_held_coordinate_round_frame())
            .or_else(|| {
                match (
                    self.type24_single_diameter_round_frame(),
                    self.type24_square_radial_round_frame(),
                ) {
                    (Some(frame), None) | (None, Some(frame)) => Some(frame),
                    (Some(_), Some(_)) | (None, None) => None,
                }
            })
    }

    #[must_use]
    pub(crate) fn terminal_scalar_frame(&self) -> Option<&SurfaceParameterScalarFrame> {
        terminal_scalar_frame_of(&self.body, &self.scalar_frames)
    }

    fn terminal_scalar_frame_has_owned_end(
        &self,
        terminal: &SurfaceParameterScalarFrame,
    ) -> Option<()> {
        let terminal_end = terminal.end()?;
        let suffix = self.body.get(terminal_end..)?;
        (matches!(suffix, [] | [0x00 | 0x10 | 0x18]) || psb::is_entity_reference(suffix))
            .then_some(())
    }

    fn type24_single_diameter_round_frame(&self) -> Option<PositionalCylinderFrame> {
        (self.boundary == SurfaceBodyBoundary::CompoundClose).then_some(())?;
        let terminal = self.scalar_frames.last()?;
        (terminal.slots.len() == 8).then_some(())?;
        self.terminal_scalar_frame_has_owned_end(terminal)?;
        let diameter = terminal.slots[1].value?;
        let corners = &terminal.slots[2..];
        let values = six_finite_scalar_values(corners)?;
        cylinder_across_diameter(
            diameter,
            [*values.first_chunk::<3>()?, *values.last_chunk::<3>()?],
        )
    }

    fn type24_square_radial_round_frame(&self) -> Option<PositionalCylinderFrame> {
        (self.boundary == SurfaceBodyBoundary::CompoundClose).then_some(())?;
        let terminal = self.scalar_frames.last()?;
        ((6..=9).contains(&terminal.slots.len())).then_some(())?;
        let repeated_diameter_shell = if terminal.slots.len() == 7 {
            if let [leading, _] = self.scalar_frames.as_slice() {
                let control_length = terminal.offset.checked_sub(leading.end()?)?;
                matches!(
                    (leading.slots.len(), leading.offset, control_length),
                    (1, 1, 1 | 3) | (1, 3, 1) | (2, 0 | 1, 1) | (3, 0, 1)
                )
            } else {
                false
            }
        } else {
            false
        };
        self.terminal_scalar_frame_has_owned_end(terminal)?;
        let corners = &terminal.slots[terminal.slots.len().checked_sub(6_usize)?..];
        let values = six_finite_scalar_values(corners)?;
        let first = *values.first_chunk::<3>()?;
        let second = *values.last_chunk::<3>()?;
        let spans = std::array::from_fn::<_, 3, _>(|axis| second[axis] - first[axis]);
        let scale = values.iter().map(|value| value.abs()).fold(1.0, f64::max);
        let mut equal_pairs = [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .filter(|(first, second)| {
                (spans[*first].abs() - spans[*second].abs()).abs() <= EPS_SURFACE_AGREEMENT * scale
            });
        let (first_radial, second_radial) = equal_pairs.next()?;
        equal_pairs.next().is_none().then_some(())?;
        let axis_index = 3_usize.checked_sub(first_radial.checked_add(second_radial)?)?;
        let diameter = f64::midpoint(spans[first_radial].abs(), spans[second_radial].abs());
        let length = spans[axis_index].abs();
        (diameter > EPS_SURFACE_NONZERO * scale).then_some(())?;
        let bounded = length > EPS_SURFACE_NONZERO * scale;
        (!repeated_diameter_shell || !bounded).then_some(())?;
        let mut origin = first;
        origin[first_radial] = f64::midpoint(first[first_radial], second[first_radial]);
        origin[second_radial] = f64::midpoint(first[second_radial], second[second_radial]);
        let mut axis = [0.0; 3];
        axis[axis_index] = if bounded {
            spans[axis_index].signum()
        } else {
            1.0
        };
        let mut ref_direction = [0.0; 3];
        ref_direction[first_radial] = spans[first_radial].signum();
        PositionalCylinderFrame::new(
            origin,
            axis,
            ref_direction,
            0.5 * diameter,
            bounded.then_some(length),
        )
    }

    fn repeated_diameter_type24_round_frame(
        &self,
        cache: &scalar::ScalarCache,
    ) -> Option<PositionalCylinderFrame> {
        let layout = self.type24_round_layout(cache)?;
        cylinder_across_diameter(layout.diameter, layout.extent_endpoints)
    }

    fn type24_held_coordinate_round_frame(&self) -> Option<PositionalCylinderFrame> {
        let [leading, controls, terminal] = self.scalar_frames.as_slice() else {
            return None;
        };
        let [leading_zero, _] = leading.slots.as_slice() else {
            return None;
        };
        (leading.offset == 0
            && leading_zero.value == Some(0.0)
            && leading.end() == Some(9)
            && self.body.get(9..11) == Some(&[0x78, 0xac])
            && controls.offset == 11)
            .then_some(())?;
        let values = match (controls.slots.as_slice(), terminal.slots.as_slice()) {
            ([_, _], [axial_start, radial_start, held, axial_end, radial_end]) => {
                (controls.end() == Some(25)
                    && self.body.get(25..27) == Some(&[0x24, 0x00])
                    && terminal.offset == 27
                    && terminal.end() == Some(self.body.len()))
                .then_some(())?;
                [
                    axial_start.value?,
                    radial_start.value?,
                    held.value?,
                    axial_end.value?,
                    radial_end.value?,
                ]
            }
            ([control], [auxiliary, axial_start, radial_start, held, axial_end, radial_end]) => {
                (control.value?.is_finite()
                    && controls.end()?.checked_add(2_usize) == Some(terminal.offset)
                    && auxiliary.value?.is_finite()
                    && matches!(self.body.get(terminal.end()?..), Some([] | [0xf7, 0x18])))
                .then_some(())?;
                [
                    axial_start.value?,
                    radial_start.value?,
                    held.value?,
                    axial_end.value?,
                    radial_end.value?,
                ]
            }
            _ => return None,
        };
        let [axial_start, radial_start, held, axial_end, radial_end] = values;
        let axial_span = axial_end - axial_start;
        let radial_span = radial_end - radial_start;
        let scale = [axial_start, radial_start, held, axial_end, radial_end]
            .into_iter()
            .map(f64::abs)
            .fold(1.0, f64::max);
        (held.is_finite()
            && axial_span.is_finite()
            && radial_span.is_finite()
            && axial_span.abs() > EPS_SURFACE_NONZERO * scale
            && radial_span.abs() > EPS_SURFACE_NONZERO * scale)
            .then_some(PositionalCylinderFrame::new(
                [axial_start, f64::midpoint(radial_start, radial_end), held],
                [axial_span.signum(), 0.0, 0.0],
                [0.0, radial_span.signum(), 0.0],
                0.5 * radial_span.abs(),
                Some(axial_span.abs()),
            )?)
    }

    fn type24_round_layout(&self, cache: &scalar::ScalarCache) -> Option<Type24RoundEnvelope> {
        self.type24_scalar_frame_round_layout()
            .or_else(|| self.type24_first_coordinate_round_layout(cache))
            .or_else(|| self.type24_split_coordinate_round_layout())
            .or_else(|| self.type24_segmented_first_coordinate_round_layout(cache))
    }

    fn type24_split_coordinate_round_layout(&self) -> Option<Type24RoundEnvelope> {
        let [leading, middle, terminal] = self.scalar_frames.as_slice() else {
            return None;
        };
        let [zero, first_diameter] = leading.slots.as_slice() else {
            return None;
        };
        let [second_diameter, a0, a1] = middle.slots.as_slice() else {
            return None;
        };
        let [b0, b1, b2] = terminal.slots.as_slice() else {
            return None;
        };
        (leading.offset == 0
            && zero.value == Some(0.0)
            && leading.end() == Some(9)
            && self.body.get(9) == Some(&0x12)
            && middle.offset == 10
            && self.body.get(middle.end()?..terminal.offset) == Some(&[0x34, 0xf0, 0x00])
            && terminal.end() == Some(self.body.len()))
        .then_some(())?;
        let diameter_endpoints = [first_diameter.value?, second_diameter.value?];
        let extent_endpoints = [
            [a0.value?, a1.value?, 0.0],
            [b0.value?, b1.value?, b2.value?],
        ];
        let diameter = (diameter_endpoints[1] - diameter_endpoints[0]).abs();
        let scale = diameter_endpoints
            .iter()
            .chain(extent_endpoints.iter().flatten())
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        (diameter > EPS_SURFACE_NONZERO * scale
            && extent_endpoints[0]
                .iter()
                .zip(extent_endpoints[1])
                .any(|(first, second)| {
                    ((second - first).abs() - diameter).abs() <= EPS_SURFACE_AGREEMENT * scale
                }))
        .then_some(Type24RoundEnvelope {
            diameter,
            extent_endpoints,
        })
    }

    fn type24_first_coordinate_round_layout(
        &self,
        cache: &scalar::ScalarCache,
    ) -> Option<Type24RoundEnvelope> {
        self.is_type24_first_coordinate_round_body().then_some(())?;
        self.type24_first_coordinate_round_envelope(
            cache,
            [
                type24_round::FIRST_DIAMETER_ENDPOINT,
                type24_round::SEPARATOR,
            ],
            [
                type24_round::SECOND_DIAMETER_ENDPOINT,
                type24_round::EXTENT_SCALARS,
            ],
            5,
            type24_round::TERMINAL,
        )
    }

    fn type24_segmented_first_coordinate_round_layout(
        &self,
        cache: &scalar::ScalarCache,
    ) -> Option<Type24RoundEnvelope> {
        self.is_type24_segmented_first_coordinate_round_body()
            .then_some(())?;
        self.type24_first_coordinate_round_envelope(
            cache,
            [type24_seg::FIRST_DIAMETER_ENDPOINT, type24_seg::LITERAL_RUN],
            [
                type24_seg::SECOND_DIAMETER_ENDPOINT,
                type24_seg::EXTENT_COORDINATES,
            ],
            6,
            type24_seg::TRAILER,
        )
    }

    fn type24_first_coordinate_round_envelope(
        &self,
        cache: &scalar::ScalarCache,
        first: [usize; 2],
        second: [usize; 2],
        coordinate_count: usize,
        end: usize,
    ) -> Option<Type24RoundEnvelope> {
        let decode_at = |offset| {
            let (value, end) =
                scalar::decode_tabulated_cylinder_first_coordinate(&self.body, offset, cache)?;
            value.is_finite().then_some((value, end))
        };
        let (first_diameter, first_end) = decode_at(first[0])?;
        (first_end == first[1]).then_some(())?;
        let (second_diameter, mut cursor) = decode_at(second[0])?;
        (cursor == second[1]).then_some(())?;
        let mut coordinates = [0.0; 6];
        for coordinate in coordinates.iter_mut().take(coordinate_count) {
            let (value, next) = decode_at(cursor)?;
            *coordinate = value;
            cursor = next;
        }
        (cursor == end).then_some(())?;
        let [a0, a1, a2, b0, b1, b2] = coordinates;
        let diameter = (second_diameter - first_diameter).abs();
        let scale = [first_diameter, second_diameter]
            .into_iter()
            .chain(coordinates.iter().copied())
            .map(f64::abs)
            .fold(1.0, f64::max);
        (diameter > EPS_SURFACE_NONZERO * scale).then_some(Type24RoundEnvelope {
            diameter,
            extent_endpoints: [[a0, a1, a2], [b0, b1, b2]],
        })
    }

    fn is_type24_first_coordinate_round_body(&self) -> bool {
        self.body.len() == type24_round::LEN
            && self.body.get(..2) == Some(&[0x4c, 0xb7])
            && self.body.get(type24_round::SEPARATOR) == Some(&0x12)
            && self.body.get(type24_round::TERMINAL) == Some(&0x18)
    }

    fn is_type24_segmented_first_coordinate_round_body(&self) -> bool {
        self.body.len() == type24_seg::LEN
            && self.body.get(type24_seg::OPENER) == Some(&0x18)
            && self
                .body
                .get(type24_seg::LITERAL_RUN..type24_seg::SECOND_DIAMETER_ENDPOINT)
                == Some(&[0x70, 0xbf, 0xe3, 0x4f, 0x05, 0x11, 0x10])
            && self.body.get(type24_seg::TRAILER..type24_seg::LEN) == Some(&[0xf7, 0x19])
    }

    fn type24_scalar_frame_round_layout(&self) -> Option<Type24RoundEnvelope> {
        let frame_reaches_body_end = |frame: &SurfaceParameterScalarFrame| {
            frame
                .end()
                .and_then(|end| self.body.get(end..))
                .is_some_and(|suffix| suffix.is_empty() || psb::is_entity_reference(suffix))
        };
        self.scalar_frames
            .iter()
            .flat_map(|frame| &frame.slots)
            .all(|slot| slot.value.is_some_and(f64::is_finite))
            .then_some(())?;
        let (diameter_endpoints, extent_endpoints) = match self.scalar_frames.as_slice() {
            [frame]
                if matches!(
                    self.body.get(..frame.offset),
                    Some([0x15] | [0x00, 0x15, 0x1c])
                ) =>
            {
                let [first, _, second, a0, a1, a2, b0, b1, b2] = frame.slots.as_slice() else {
                    return None;
                };
                frame_reaches_body_end(frame).then_some(())?;
                (
                    [first.value?, second.value?],
                    [
                        [a0.value?, a1.value?, a2.value?],
                        [b0.value?, b1.value?, b2.value?],
                    ],
                )
            }
            [leading, trailing] if leading.slots.len() == 1 => {
                let leading_end = leading.end()?;
                let [first] = leading.slots.as_slice() else {
                    return None;
                };
                let [second, a0, a1, a2, b0, b1, b2] = trailing.slots.as_slice() else {
                    return None;
                };
                let controls_match = (leading.offset == 1
                    && matches!(self.body.first(), Some(0x11..=0x14))
                    && Some(trailing.offset) == leading_end.checked_add(1_usize)
                    && matches!(self.body.get(leading_end), Some(0x11..=0x14)))
                    || (leading.offset == 1
                        && self.body.first() == Some(&0x14)
                        && self.body.get(leading_end..trailing.offset)
                            == Some(&[0x00, 0x13, 0x1a]))
                    || (leading.offset == 1
                        && self.body.first() == Some(&0x12)
                        && self.body.get(leading_end..trailing.offset)
                            == Some(&[0x00, 0x11, 0x13]))
                    || (leading.offset == 3
                        && self.body.get(..3) == Some(&[0x00, 0x11, 0x13])
                        && self.body.get(leading_end..trailing.offset) == Some(&[0x14]))
                    || (leading.offset == 5
                        && self.body.get(..2) == Some(&[0xeb, 0xba])
                        && self.body.get(leading_end..trailing.offset) == Some(&[0x12]));
                (controls_match && frame_reaches_body_end(trailing)).then_some(())?;
                (
                    [first.value?, second.value?],
                    [
                        [a0.value?, a1.value?, a2.value?],
                        [b0.value?, b1.value?, b2.value?],
                    ],
                )
            }
            [leading, trailing] => {
                let leading_end = leading.end()?;
                let [_, first] = leading.slots.as_slice() else {
                    return None;
                };
                let [second, a0, a1, a2, b0, b1, b2] = trailing.slots.as_slice() else {
                    return None;
                };
                ((leading.offset == 0
                    || (leading.offset == 1 && matches!(self.body.first(), Some(0x19 | 0x32))))
                    && self.body.get(leading_end..trailing.offset) == Some(&[0x12])
                    && frame_reaches_body_end(trailing))
                .then_some(())?;
                (
                    [first.value?, second.value?],
                    [
                        [a0.value?, a1.value?, a2.value?],
                        [b0.value?, b1.value?, b2.value?],
                    ],
                )
            }
            _ => return None,
        };
        let diameter = (diameter_endpoints[1] - diameter_endpoints[0]).abs();
        let scale = diameter_endpoints
            .iter()
            .chain(extent_endpoints.iter().flatten())
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        (diameter > EPS_SURFACE_NONZERO * scale).then_some(())?;
        extent_endpoints[0]
            .iter()
            .zip(extent_endpoints[1])
            .any(|(first, second)| {
                ((second - first).abs() - diameter).abs() <= EPS_SURFACE_AGREEMENT * scale
            })
            .then_some(Type24RoundEnvelope {
                diameter,
                extent_endpoints,
            })
    }

    #[must_use]
    pub(crate) fn extrusion_direction(&self) -> Option<[f64; 3]> {
        let kind = self.kind();
        if kind != SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder) {
            return None;
        }
        let direction = self.scalar_frames.first()?;
        let [x, y, z] = direction.slots.as_slice() else {
            return None;
        };
        let separator = self.opaque_spans.first()?;
        if Some(separator.offset) != direction.end()
            || !separator.raw.starts_with(&[0x00, 0x0c, 0x9a])
        {
            return None;
        }
        let direction = [x.value?, y.value?, z.value?];
        direction
            .iter()
            .all(|value| value.is_finite())
            .then_some(direction)
    }

    #[must_use]
    pub(crate) fn line_extrusion_frame(&self) -> Option<LineExtrusionFrame> {
        if self.boundary != SurfaceBodyBoundary::CompoundClose {
            return None;
        }
        let direction_values = self.extrusion_direction()?;
        if let [direction, directrix] = self.scalar_frames.as_slice() {
            let [start_x, start_y, start_z, end_x, end_y, end_z] = directrix.slots.as_slice()
            else {
                return None;
            };
            let directrix_points = [
                [start_x.value?, start_y.value?, start_z.value?],
                [end_x.value?, end_y.value?, end_z.value?],
            ];
            directrix_points
                .as_flattened()
                .iter()
                .all(|value| value.is_finite())
                .then_some(())?;
            let first_gap = self.opaque_spans.first()?;
            if Some(first_gap.offset) != direction.end()
                || first_gap.raw != [0x00, 0x0c, 0x9a]
                || Some(directrix.offset) != first_gap.offset.checked_add(first_gap.raw.len())
            {
                return None;
            }
            if self.opaque_spans.len() > 2 {
                return None;
            }
            if let Some(reference) = self.opaque_spans.get(1) {
                if Some(reference.offset) != directrix.end()
                    || !psb::is_entity_reference(&reference.raw)
                {
                    return None;
                }
            }
            return Some(LineExtrusionFrame {
                direction: direction_values,
                directrix: directrix_points,
            })
            .filter(|frame| frame.plane_axes().is_some());
        }

        let frame = self.tabulated_cylinder_frame()?;
        let [start_x, start_y, start_z, end_x, end_y, end_z] = frame.values().get();
        Some(LineExtrusionFrame {
            direction: direction_values,
            directrix: [[start_x, start_y, start_z], [end_x, end_y, end_z]],
        })
        .filter(|frame| frame.plane_axes().is_some())
    }
}

/// The cylinder whose envelope corners lie one diameter apart along exactly one
/// coordinate. The rest of the corner displacement is the axis.
fn cylinder_across_diameter(
    diameter: f64,
    [first, second]: [[f64; 3]; 2],
) -> Option<PositionalCylinderFrame> {
    let spans = crate::vecmath::sub(second, first);
    let scale = first
        .into_iter()
        .chain(second)
        .chain([diameter])
        .map(f64::abs)
        .fold(1.0, f64::max);
    (diameter.is_finite() && diameter > EPS_SURFACE_NONZERO * scale).then_some(())?;
    let radial_axis =
        exactly_one((0..3).filter(|axis| {
            (spans[*axis].abs() - diameter).abs() <= EPS_SURFACE_AGREEMENT * scale
        }))?;
    let mut axis = spans;
    axis[radial_axis] = 0.0;
    let (axis, length) = crate::vecmath::normalize_with_length(axis)?;
    (length > EPS_SURFACE_NONZERO * scale).then_some(())?;
    let mut origin = first;
    origin[radial_axis] = f64::midpoint(first[radial_axis], second[radial_axis]);
    let mut ref_direction = [0.0; 3];
    ref_direction[radial_axis] = spans[radial_axis].signum();
    PositionalCylinderFrame::new(
        origin,
        (*axis.as_raw()).into(),
        ref_direction,
        0.5 * diameter,
        Some(length),
    )
}

fn type24_round_edge_shell_end(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    match body {
        [0x1b | 0x34, _, 0x00, ..] => Some(3),
        [0x5a, 0xb2, ..] => Some(2),
        [0x39, 0x19 | 0x29, 0x00, ..] => Some(3),
        [0x18, ..] => Some(1),
        [0x32, _, _, _, _, _, _, _, ..] => Some(8),
        [0x19, ..] => scalar::decode_round_edge_coordinate(body, 1, cache).map(|(_, end)| end),
        [0xeb..=0xed, 0xba, _, _, _, ..] => Some(5),
        _ => None,
    }
}

fn type24_round_edge_separator_end(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    if matches!(body.get(offset), Some(0x90 | 0x91)) {
        let (_, end) = scalar::decode_round_edge_coordinate(body, offset, cache)?;
        return (Some(end) == offset.checked_add(7_usize) && body.get(end) == Some(&0x2d))
            .then_some(end);
    }
    if matches!(body.get(offset), Some(0x11..=0x14)) {
        return offset.checked_add(1_usize);
    }
    if matches!(body.get(offset), Some(0x00 | 0x34)) {
        let start = offset.checked_add(1_usize)?;
        let end = offset.checked_add(3_usize)?;
        return body.get(start..end).map(|_| end);
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalSystemClassification {
    Simple,
    Unclassified,
    StoredRow,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaneLocalSystem {
    pub(crate) surface_id: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) slots: [Option<f64>; 12],
    pub(crate) layout: Option<scalar::PlaneSupportFrameLayout>,
    pub(crate) classification: LocalSystemClassification,
    pub(crate) row_offset: usize,
    pub(crate) offset: usize,
}

impl PlaneLocalSystem {
    pub(crate) fn has_complete_frame(&self) -> bool {
        let frame = self.frame();
        frame.origin.is_some() && frame.normal.is_some() && frame.u_axis.is_some()
    }

    pub(crate) fn complete_slots(&self) -> Option<[f64; 12]> {
        let mut slots = [0.0; 12];
        for (value, slot) in slots.iter_mut().zip(self.slots) {
            *value = slot?;
        }
        Some(slots)
    }

    pub(crate) fn frame(&self) -> PlaneFrame {
        match self.layout {
            Some(scalar::PlaneSupportFrameLayout::DirectNormalTriples) => {
                plane_direct_frame(&self.slots)
            }
            Some(scalar::PlaneSupportFrameLayout::MatrixColumns) => plane_matrix_frame(&self.slots),
            Some(scalar::PlaneSupportFrameLayout::RotationColumns) => {
                let Some(slots) = self.complete_slots() else {
                    return PlaneFrame::without_directions(None);
                };
                let [.., origin] = local_system_lanes(slots);
                let origin = Some(origin);
                let Some((u, n)) = scalar::rotation_plane_axes(&slots) else {
                    return PlaneFrame::without_directions(origin);
                };
                PlaneFrame::with_directions(
                    origin,
                    UnitVector3::new(Vector3::from(u)),
                    UnitVector3::new(Vector3::from(n)),
                )
            }
            _ => plane_frame(&self.slots),
        }
    }
}

pub(crate) fn uses_matrix_column_frame(frame: &PlaneLocalSystem) -> bool {
    if frame.layout == Some(scalar::PlaneSupportFrameLayout::RotationColumns) {
        let decoded = frame.frame();
        return decoded.origin.is_some()
            && decoded.u_axis.is_some()
            && decoded.normal().is_some_and(|normal| {
                normal
                    .into_iter()
                    .filter(|component| component.abs() > EPS_AXIS_COMPONENT_NONZERO)
                    .count()
                    > 1
            });
    }
    let matrix = plane_matrix_frame(&frame.slots);
    let frame = frame.frame();
    let Some(matrix_u_axis) = matrix.u_axis else {
        return false;
    };
    let Some(matrix_normal) = matrix.normal else {
        return false;
    };
    let directions_agree = |left: UnitVector3, right: UnitVector3| {
        let left: [f64; 3] = Vector3::from(left).into();
        let right: [f64; 3] = Vector3::from(right).into();
        left.into_iter().zip(right).all(|(left, right)| {
            (left - right).abs() <= EPS_PLANE_FRAME_SCALE * left.abs().max(right.abs()).max(1.0)
        })
    };
    frame.origin == matrix.origin
        && frame
            .u_axis
            .is_some_and(|u_axis| directions_agree(u_axis, matrix_u_axis))
        && frame
            .normal
            .is_some_and(|normal| directions_agree(normal, matrix_normal))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlaneEnvelope {
    Standard {
        bounds_2d: [[Option<f64>; 2]; 2],
        corners_3d: [[Option<f64>; 3]; 2],
    },
    /// `0x0e` variant with three prefix values and two 3D corner triples.
    Compact {
        prefix: [Option<f64>; 3],
        corners_3d: [[Option<f64>; 3]; 2],
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaneEnvelopeRecord {
    pub(crate) surface_id: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) envelope: PlaneEnvelope,
    pub(crate) corner_coordinate_equal: [Option<bool>; 3],
    pub(crate) scalar_tokens: Vec<cadmpeg_ir::native::bytes::NativeBytes>,
    pub(crate) row_offset: usize,
    pub(crate) offset: usize,
}

impl PlaneEnvelopeRecord {
    pub(crate) fn corners_3d(&self) -> &[[Option<f64>; 3]; 2] {
        match &self.envelope {
            PlaneEnvelope::Standard { corners_3d, .. }
            | PlaneEnvelope::Compact { corners_3d, .. } => corners_3d,
        }
    }

    /// The plane on model axis `axis` when both stored corners agree on it.
    pub(crate) fn plane_on(&self, axis: usize) -> Option<OutlinePlane> {
        (axis < 3 && self.corner_coordinate_equal[axis] == Some(true)).then_some(())?;
        let coordinate = self.corners_3d()[0][axis]?;
        Some(OutlinePlane::held(
            self.surface_id,
            axis,
            coordinate,
            self.offset,
        ))
    }

    /// The plane at the one coordinate that [`sole_held_axis`] proves.
    pub(crate) fn held_plane(&self) -> Option<OutlinePlane> {
        self.plane_on(sole_held_axis(self.corner_coordinate_equal)?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OutlinePlane {
    pub(crate) surface_id: u32,
    pub(crate) origin: [f64; 3],
    pub(crate) normal: UnitVector3,
    pub(crate) u_axis: UnitVector3,
    pub(crate) offset: usize,
}

impl OutlinePlane {
    /// The plane that holds the coordinate of model axis `axis`.
    fn held(surface_id: u32, axis: usize, coordinate: f64, offset: usize) -> Self {
        let mut origin = [0.0; 3];
        origin[axis] = coordinate;
        let normal = [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
        ][axis];
        Self {
            surface_id,
            origin,
            normal,
            u_axis: ReferenceRule::CREO_OUTLINE_PLANE.direction(normal),
            offset,
        }
    }

    pub(crate) fn normal(&self) -> [f64; 3] {
        Vector3::from(self.normal).into()
    }

    pub(crate) fn u_axis(&self) -> [f64; 3] {
        Vector3::from(self.u_axis).into()
    }
}

pub(crate) fn unique_outline_plane(
    planes: &[OutlinePlane],
    surface_id: u32,
) -> Option<&OutlinePlane> {
    exactly_one(planes.iter().filter(|plane| plane.surface_id == surface_id))
}

/// The one axis on which the two corners of a flat box are equal, when they are
/// proven to differ on the other two.
pub(crate) fn sole_held_axis(equal: [Option<bool>; 3]) -> Option<usize> {
    (!equal.contains(&None)).then_some(())?;
    exactly_one((0..3).filter(|axis| equal[*axis] == Some(true)))
}

fn outline_planes(envelopes: &[PlaneEnvelopeRecord]) -> Vec<OutlinePlane> {
    let mut result = envelopes
        .iter()
        .filter_map(PlaneEnvelopeRecord::held_plane)
        .collect::<Vec<_>>();
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

pub(crate) fn positional_frame_planes(
    parameters: &[SurfaceParameterRecord],
    rows: &[SurfaceRow],
) -> Vec<OutlinePlane> {
    let unique_parameters =
        crate::uniqueness::UniqueById::new(parameters, |record| record.surface_id);
    let unique_rows = crate::uniqueness::UniqueById::new(rows, |row| row.id);
    let mut result = Vec::new();
    for record in parameters {
        if record.boundary != SurfaceBodyBoundary::CompoundClose
            || unique_parameters.get(record.surface_id) != Some(record)
            || unique_rows
                .get(record.surface_id)
                .is_none_or(|row| row.kind != SurfaceKind::Plane)
        {
            continue;
        }
        let marked_frames = record.scalar_frames.iter().filter_map(|frame| {
            (frame.slots.len() == 6
                && frame
                    .offset
                    .checked_sub(3_usize)
                    .and_then(|start| record.body.get(start..frame.offset))
                    == Some(&[0x00, 0x0c, 0x9a]))
            .then_some((frame.offset, frame.slots.as_slice()))
        });
        let auxiliary_frame = (|| {
            let [leading, terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            let [_, corners @ ..] = terminal.slots.as_slice() else {
                return None;
            };
            (leading.offset == 3
                && leading.slots.len() == 1
                && leading.end() == Some(10)
                && terminal.offset == 18
                && corners.len() == 6
                && terminal.end() == Some(record.body.len())
                && record.opaque_spans.len() == 2
                && record.opaque_spans[0].offset == 0
                && record.opaque_spans[0].raw.len() == 3
                && record.opaque_spans[1].offset == 10
                && record.opaque_spans[1].raw.len() == 8)
                .then(|| (corners[0].offset, corners))
        })();
        let suffixed_auxiliary_frame = (|| {
            if complete_standard_plane_envelope_slots(&record.body, &scalar::ScalarCache::default())
                .is_some()
            {
                return None;
            }
            let frame_end = record.body.len().checked_sub(2)?;
            let mut frames = record.scalar_frames.iter().filter(|frame| {
                (7..=10).contains(&frame.slots.len()) && frame.end() == Some(frame_end)
            });
            let terminal = frames.next()?;
            frames.next().is_none().then_some(())?;
            record.body.ends_with(&[0xf7, 0x0c]).then_some(())?;
            let corners = &terminal.slots[terminal.slots.len().checked_sub(6_usize)?..];
            Some((corners[0].offset, corners))
        })();
        let terminal_corner_frame = (|| {
            let frame_end = record.body.len().checked_sub(2)?;
            record.body.ends_with(&[0xf7, 0x1f]).then_some(())?;
            let [terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            ((6..=10).contains(&terminal.slots.len()) && terminal.end() == Some(frame_end))
                .then_some(())?;
            let corners = &terminal.slots[terminal.slots.len().checked_sub(6_usize)?..];
            Some((corners[0].offset, corners))
        })();
        let split_terminal_corner_frame = (|| {
            let frame_end = record.body.len().checked_sub(2)?;
            record.body.ends_with(&[0xf7, 0x1f]).then_some(())?;
            let [leading, terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            ((1..=2).contains(&leading.slots.len()) && terminal.slots.len() == 8).then_some(())?;
            let [prefix, controls, trailer] = record.opaque_spans.as_slice() else {
                return None;
            };
            (prefix.offset == 0
                && prefix.raw.len() == leading.offset
                && Some(controls.offset) == leading.end()
                && controls.raw.len() == terminal.offset.checked_sub(leading.end()?)?
                && trailer.offset == frame_end
                && trailer.raw.len() == 2
                && terminal.end() == Some(frame_end))
            .then_some(())?;
            let corners = &terminal.slots[2..];
            Some((corners[0].offset, corners))
        })();
        let mut candidates = Vec::new();
        for (offset, slots) in marked_frames
            .chain(auxiliary_frame)
            .chain(suffixed_auxiliary_frame)
            .chain(terminal_corner_frame)
            .chain(split_terminal_corner_frame)
        {
            if slots.len() != 6 {
                continue;
            }
            let Some(values) = (|| {
                let mut values = [0.0; 6];
                for (index, slot) in slots.iter().enumerate() {
                    values[index] = slot.value?;
                }
                Some(values)
            })() else {
                continue;
            };
            if !values.iter().all(|value| value.is_finite()) {
                continue;
            }
            let scale = values.iter().map(|value| value.abs()).fold(1.0, f64::max);
            let equal = [
                Some((values[0] - values[3]).abs() <= EPS_SURFACE_AGREEMENT * scale),
                Some((values[1] - values[4]).abs() <= EPS_SURFACE_AGREEMENT * scale),
                Some((values[2] - values[5]).abs() <= EPS_SURFACE_AGREEMENT * scale),
            ];
            let Some(axis) = sole_held_axis(equal) else {
                continue;
            };
            let Some(plane_offset) = record.body_offset.checked_add(offset) else {
                continue;
            };
            candidates.push(OutlinePlane::held(
                record.surface_id,
                axis,
                values[axis],
                plane_offset,
            ));
        }
        candidates.dedup_by(|first, second| {
            first.origin == second.origin
                && first.normal == second.normal
                && first.u_axis == second.u_axis
        });
        if let [candidate] = candidates.as_slice() {
            result.push(candidate.clone());
        }
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

fn frames_by_surface_id(frames: &[PlaneLocalSystem]) -> HashMap<u32, Vec<&PlaneLocalSystem>> {
    let mut index: HashMap<u32, Vec<&PlaneLocalSystem>> = HashMap::new();
    for frame in frames {
        index.entry(frame.surface_id).or_default().push(frame);
    }
    index
}

#[must_use]
pub(crate) fn frame_bound_outline_plane(
    record: &PlaneEnvelopeRecord,
    frames: &[PlaneLocalSystem],
) -> Option<OutlinePlane> {
    let matching: Vec<&PlaneLocalSystem> = frames
        .iter()
        .filter(|frame| frame.surface_id == record.surface_id)
        .collect();
    frame_bound_outline_plane_in(record, &matching)
}

fn frame_bound_outline_plane_in(
    record: &PlaneEnvelopeRecord,
    frames: &[&PlaneLocalSystem],
) -> Option<OutlinePlane> {
    let vectors_agree = |first: UnitVector3, second: UnitVector3| {
        let first: [f64; 3] = Vector3::from(first).into();
        let second: [f64; 3] = Vector3::from(second).into();
        first.iter().zip(second).all(|(first, second)| {
            (first - second).abs() <= EPS_FRAME_AGREEMENT * first.abs().max(second.abs()).max(1.0)
        })
    };
    let mut support_frames = frames.iter().filter_map(|frame| {
        let frame = frame.frame();
        Some((frame.normal?, frame.u_axis?))
    });
    let (normal, u_axis) = support_frames.next()?;
    if support_frames.any(|(candidate_normal, candidate_u_axis)| {
        !vectors_agree(normal, candidate_normal) || !vectors_agree(u_axis, candidate_u_axis)
    }) {
        return None;
    }
    let normal_components: [f64; 3] = Vector3::from(normal).into();
    let mut axes = normal_components
        .iter()
        .enumerate()
        .filter_map(|(axis, value)| (value.abs() > EPS_AXIS_COMPONENT_NONZERO).then_some(axis));
    let axis = axes.next()?;
    if axes.next().is_some() {
        return None;
    }
    let held_slot = 4_usize.checked_add(axis)?;
    let shortened_held_coordinate = record.scalar_tokens.len() == 10
        && record.scalar_tokens[..8]
            .iter()
            .all(|token| !token.is_empty())
        && record.scalar_tokens[8..]
            .iter()
            .all(|token| token.is_empty())
        && !record.scalar_tokens[held_slot].is_empty()
        && record.scalar_tokens[held_slot] == record.scalar_tokens[7];
    if record.corner_coordinate_equal[axis] != Some(true) && !shortened_held_coordinate {
        return None;
    }
    if record.corner_coordinate_equal == [Some(true); 3]
        && frames.iter().any(|frame| {
            frame.surface_id == record.surface_id
                && frame.classification == LocalSystemClassification::StoredRow
        })
    {
        return None;
    }
    let corners = record.corners_3d();
    let coordinate = corners[0][axis]?;
    let mut origin = [0.0; 3];
    origin[axis] = coordinate;
    Some(OutlinePlane {
        surface_id: record.surface_id,
        origin,
        normal,
        u_axis,
        offset: record.offset,
    })
}

fn envelope_bounds_match_frame(record: &PlaneEnvelopeRecord, frame: &PlaneFrame) -> bool {
    let PlaneEnvelope::Standard {
        bounds_2d,
        corners_3d,
    } = &record.envelope
    else {
        return false;
    };
    let (Some(origin), Some(normal), Some(u)) = (frame.origin, frame.normal(), frame.u_axis())
    else {
        return false;
    };
    let [[Some(u0), Some(v0)], [Some(u1), Some(v1)]] = *bounds_2d else {
        return false;
    };
    let mut envelope = [u0, v0, u1, v1, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (axis, (low_slot, high_slot)) in
        [(4_usize, 7_usize), (5_usize, 8_usize), (6_usize, 9_usize)]
            .into_iter()
            .enumerate()
    {
        let (Some(a), Some(b)) = (corners_3d[0][axis], corners_3d[1][axis]) else {
            return false;
        };
        envelope[low_slot] = a.min(b);
        envelope[high_slot] = a.max(b);
    }
    scalar::sheet_frames::chart_reproduces_envelope(&envelope, origin, u, cross(normal, u))
}

/// Whether every resolved frame of the record's surface admits the record;
/// `None` when no frame can be compared with it.
fn envelope_agrees_with_frames(
    record: &PlaneEnvelopeRecord,
    frames: &[&PlaneLocalSystem],
) -> Option<bool> {
    let corners = record.corners_3d();
    let mut found = false;
    for frame in frames {
        let frame = frame.frame();
        let (Some(origin), Some(normal)) = (frame.origin, frame.normal()) else {
            continue;
        };
        let mut axes = normal
            .iter()
            .enumerate()
            .filter_map(|(axis, value)| (value.abs() > EPS_AXIS_COMPONENT_NONZERO).then_some(axis));
        let (Some(axis), None) = (axes.next(), axes.next()) else {
            let PlaneEnvelope::Standard {
                bounds_2d: [[Some(_), Some(_)], [Some(_), Some(_)]],
                ..
            } = record.envelope
            else {
                continue;
            };
            found = true;
            if !envelope_bounds_match_frame(record, &frame) {
                return Some(false);
            }
            continue;
        };
        found = true;
        let (Some(first), Some(second)) = (corners[0][axis], corners[1][axis]) else {
            return Some(false);
        };
        let scale = first
            .abs()
            .max(second.abs())
            .max(origin[axis].abs())
            .max(1.0);
        if record.corner_coordinate_equal[axis] != Some(true)
            || (first - origin[axis]).abs() > EPS_FRAME_AGREEMENT * scale
            || (second - origin[axis]).abs() > EPS_FRAME_AGREEMENT * scale
        {
            return Some(false);
        }
    }
    found.then_some(true)
}

pub(crate) fn reconcile_plane_envelope_literals(
    envelopes: &mut [PlaneEnvelopeRecord],
    frames: &[PlaneLocalSystem],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let frame_index = frames_by_surface_id(frames);
    for record in envelopes {
        let surface_frames = frame_index
            .get(&record.surface_id)
            .map_or(&[][..], Vec::as_slice);
        if surface_frames
            .iter()
            .any(|frame| frame.classification == LocalSystemClassification::StoredRow)
        {
            continue;
        }
        let has_frame = surface_frames
            .iter()
            .any(|frame| frame.has_complete_frame());
        let agrees = |candidate: &PlaneEnvelopeRecord| {
            if has_frame {
                envelope_agrees_with_frames(candidate, surface_frames)
            } else {
                Some(candidate.held_plane().is_some())
            }
        };
        if !matches!(record.envelope, PlaneEnvelope::Standard { .. })
            || agrees(record) != Some(false)
        {
            continue;
        }
        let body = record
            .body
            .strip_suffix(&[0xf7, 0x0c])
            .unwrap_or(&record.body);
        let literal = plane_envelope_literal_slots(body, cache)
            .and_then(|slots| {
                plane_envelope_record(
                    record.surface_id,
                    record.row_offset,
                    record.offset,
                    &record.body,
                    &slots,
                )
            })
            .filter(|literal| agrees(literal) == Some(true));
        if let Some(literal) = literal {
            *record = literal;
        } else if has_frame && record.corner_coordinate_equal != [Some(true); 3] {
            losses.push(crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note(format!(
                "Plane {} envelope at byte {} agrees with its local system in no scalar reading; the first reading is kept",
                record.surface_id, record.offset
            )));
        }
    }
}

pub(crate) fn placed_outline_planes(
    envelopes: &[PlaneEnvelopeRecord],
    frames: &[PlaneLocalSystem],
) -> Vec<OutlinePlane> {
    let frame_index = frames_by_surface_id(frames);
    let mut frame_bound = Vec::new();
    for record in envelopes {
        let surface_frames = frame_index
            .get(&record.surface_id)
            .map_or(&[][..], Vec::as_slice);
        if let Some(plane) = frame_bound_outline_plane_in(record, surface_frames) {
            frame_bound.push(plane);
        }
    }
    frame_bound.as_mut_slice().sort_by_key(|left| left.offset);
    let mut frame_bound_ids = BTreeSet::new();
    for plane in &frame_bound {
        frame_bound_ids.insert(plane.surface_id);
    }
    let mut matrix_frame_ids = BTreeSet::new();
    for frame in frames
        .iter()
        .filter(|frame| uses_matrix_column_frame(frame))
    {
        matrix_frame_ids.insert(frame.surface_id);
    }
    let mut result = outline_planes(envelopes);
    result.retain(|plane| {
        !frame_bound_ids.contains(&plane.surface_id)
            && !matrix_frame_ids.contains(&plane.surface_id)
    });
    for plane in frame_bound {
        result.push(plane);
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

const BOUNDARY_TYPES: &[BoundaryType] = &[
    BoundaryType::Code00,
    BoundaryType::Code01,
    BoundaryType::Code06,
    BoundaryType::Code08,
    BoundaryType::CodeF6,
];

/// One counted `srf_array` frame. The frames of a payload are in offset order
/// and share no byte.
#[derive(Debug, Clone)]
struct SurfaceArrayFrame {
    span: Range<usize>,
    count: usize,
}

impl SurfaceArrayFrame {
    /// Whether the frame holds as many of `rows` as it counts.
    fn is_complete(&self, rows: &[SurfaceRow]) -> bool {
        rows_within(rows, &self.span).len() == self.count
    }
}

/// The rows, which are in offset order, that start inside `span`.
fn rows_within<'a>(rows: &'a [SurfaceRow], span: &Range<usize>) -> &'a [SurfaceRow] {
    let start = rows.partition_point(|row| row.offset < span.start);
    let length = rows[start..].partition_point(|row| row.offset < span.end);
    let Some(end) = start.checked_add(length) else {
        return &[];
    };
    &rows[start..end]
}

/// The one of `items` whose span holds `offset`. The spans are in offset order
/// and disjoint.
pub(crate) fn frame_containing<T>(
    items: &[T],
    offset: usize,
    span: impl Fn(&T) -> &Range<usize>,
) -> Option<&T> {
    items[..items.partition_point(|item| span(item).start <= offset)]
        .last()
        .filter(|item| span(item).contains(&offset))
}

/// The frame of a row, and the bytes from the row to the next row of its frame.
fn row_spans<'a>(
    row: &SurfaceRow,
    rows: &[SurfaceRow],
    frames: &'a [Range<usize>],
) -> Option<(&'a Range<usize>, Range<usize>)> {
    let frame = frame_containing(frames, row.offset, |span| span)?;
    let end = rows_within(rows, &(row.offset.checked_add(1_usize)?..frame.end))
        .first()
        .map_or(frame.end, |next| next.offset);
    Some((frame, row.offset..end))
}

fn cylinder_prototypes_in(
    prototypes: &[SurfacePrototypeRecord],
    span: Range<usize>,
) -> impl Iterator<Item = &SurfacePrototypeRecord> {
    prototypes.iter().filter(move |prototype| {
        prototype.family == SurfacePrototypeFamily::Cylinder && span.contains(&prototype.offset)
    })
}

struct ForwardFind<'a> {
    haystack: &'a [u8],
    needle: &'a [u8],
    previous: Option<(usize, Option<usize>)>,
}

impl<'a> ForwardFind<'a> {
    fn new(haystack: &'a [u8], needle: &'a [u8]) -> Self {
        Self {
            haystack,
            needle,
            previous: None,
        }
    }

    fn at_or_after(&mut self, from: usize) -> Option<usize> {
        if let Some((searched, found)) = self.previous {
            if searched <= from && found.is_none_or(|at| at >= from) {
                return found;
            }
        }
        let found = find(self.haystack, self.needle, from);
        self.previous = Some((from, found));
        found
    }
}

fn surface_array_frames(payload: &[u8]) -> impl Iterator<Item = SurfaceArrayFrame> + '_ {
    const LABEL: &[u8] = b"srf_array\0";
    let mut search = 0;
    let mut terminators =
        psb::GEOMETRY_ARRAY_LABELS.map(|terminator| ForwardFind::new(payload, terminator));
    std::iter::from_fn(move || loop {
        let label = find(payload, LABEL, search)?;
        let start = label.checked_add(LABEL.len())?;
        search = start;
        if payload.get(start) != Some(&psb::token::ARRAY_OPEN) {
            continue;
        }
        let Some((count, after_count)) = start
            .checked_add(1_usize)
            .and_then(|at| compact_int(payload, at))
        else {
            continue;
        };
        let Ok(count) = usize::try_from(count) else {
            continue;
        };
        let mut end = payload.len();
        for terminator in &mut terminators {
            if let Some(offset) = terminator.at_or_after(after_count) {
                end = end.min(offset);
            }
        }
        return Some(SurfaceArrayFrame {
            span: after_count..end,
            count,
        });
    })
}

pub(crate) fn rows(payload: &[u8]) -> Vec<SurfaceRow> {
    rows_with_boundaries(payload, BOUNDARY_TYPES)
}

pub(crate) fn counted_row_bounds(payload: &[u8]) -> Vec<(SurfaceRow, usize)> {
    let mut frames = surface_array_frames(payload).peekable();
    if frames.peek().is_none() {
        return Vec::new();
    }
    let rows = rows(payload);
    frames
        .filter(|frame| frame.is_complete(&rows))
        .flat_map(|frame| {
            rows_within(&rows, &frame.span)
                .iter()
                .map(move |row| (row.clone(), frame.span.end))
        })
        .collect()
}

/// Whether every `srf_array` label opens a counted frame whose count equals
/// its uniquely identified rows. A repeated identity in any frame fails.
pub(crate) fn every_row_frame_is_complete(payload: &[u8]) -> bool {
    let labels = cadmpeg_core::bytes::find_iter(payload, b"srf_array\0").count();
    let frames = surface_array_frames(payload).collect::<Vec<_>>();
    let rows = rows(payload);
    frames.len() == labels && frames.iter().all(|frame| frame.is_complete(&rows))
}

pub(crate) fn complete_surface_array_bounds(payload: &[u8]) -> Vec<Range<usize>> {
    complete_surface_array_bounds_for_rows(payload, &rows(payload))
}

/// The spans of the complete surface arrays of one section.
type SurfaceArraySpans = std::rc::Rc<[Range<usize>]>;

/// The spans of the complete surface arrays of each section, by the offset of
/// the section.
#[derive(Default)]
pub(crate) struct SurfaceArrayMemo(Option<std::cell::RefCell<BTreeMap<usize, SurfaceArraySpans>>>);

impl SurfaceArrayMemo {
    pub(crate) fn on() -> Self {
        Self(Some(std::cell::RefCell::default()))
    }

    pub(crate) fn of(&self, section_offset: usize, payload: &[u8]) -> SurfaceArraySpans {
        let read = || SurfaceArraySpans::from(complete_surface_array_bounds(payload));
        match &self.0 {
            Some(memo) => memo
                .borrow_mut()
                .entry(section_offset)
                .or_insert_with(read)
                .clone(),
            None => read(),
        }
    }
}

fn complete_surface_array_bounds_for_rows(
    payload: &[u8],
    rows: &[SurfaceRow],
) -> Vec<Range<usize>> {
    surface_array_frames(payload)
        .filter(|frame| frame.count != 0 && frame.is_complete(rows))
        .map(|frame| frame.span)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackedRowReading {
    pub(crate) frame_start: Option<usize>,
    pub(crate) kept: KeptRowReading,
    pub(crate) replaced: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptRowReading {
    Packed,
    Compact,
    /// Two or more rows that can each start a row have one identifier.
    Neither,
    /// The frame holds more candidate rows than it declares; all its rows are withheld.
    Overfull {
        declared: usize,
    },
}

fn rows_with_boundaries(payload: &[u8], boundary_types: &[BoundaryType]) -> Vec<SurfaceRow> {
    rows_and_packed_readings(payload, boundary_types).0
}

fn framed_rows(
    candidates: Vec<SurfaceRow>,
    frames: &[SurfaceArrayFrame],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    if frames.is_empty() {
        return (candidates, Vec::new());
    }
    let mut framed = Vec::new();
    let mut overfull = Vec::new();
    for frame in frames {
        let inside = rows_within(&candidates, &frame.span);
        if inside.len() <= frame.count {
            framed.extend_from_slice(inside);
        } else {
            overfull.push(PackedRowReading {
                frame_start: Some(frame.span.start),
                kept: KeptRowReading::Overfull {
                    declared: frame.count,
                },
                replaced: inside.len(),
            });
        }
    }
    (framed, overfull)
}

const READING_CHOICE_BOUNDARY_FILTERS: [&[BoundaryType]; 2] = [
    BOUNDARY_TYPES,
    &[BoundaryType::Code00, BoundaryType::Code06],
];

struct RowCandidates {
    rows: Vec<SurfaceRow>,
    /// The rows at row starts whose identifier another such row has.
    repeated: Vec<SurfaceRow>,
}

struct RowReadings {
    packed: RowCandidates,
    compact: RowCandidates,
    frames: Vec<SurfaceArrayFrame>,
}

impl RowReadings {
    fn new(payload: &[u8]) -> Self {
        let fields = RowFields::new(payload);
        Self {
            packed: row_candidates(payload, row_prefix::RowReading::Packed, &fields),
            compact: row_candidates(payload, row_prefix::RowReading::Compact, &fields),
            frames: fields.frames,
        }
    }

    fn frame_of(&self, row: &SurfaceRow) -> Option<usize> {
        frame_containing(&self.frames, row.offset, |frame| &frame.span)
            .map(|frame| frame.span.start)
    }

    fn kept(
        &self,
        candidates: &[SurfaceRow],
        boundary_types: &[BoundaryType],
    ) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
        framed_rows(
            candidates
                .iter()
                .filter(|row| boundary_types.contains(&row.boundary_type))
                .cloned()
                .collect(),
            &self.frames,
        )
    }

    fn packed_chosen(&self) -> bool {
        READING_CHOICE_BOUNDARY_FILTERS
            .iter()
            .all(|boundary_types| {
                let (packed, _) = self.kept(&self.packed.rows, boundary_types);
                let (compact, _) = self.kept(&self.compact.rows, boundary_types);
                let mut available: BTreeMap<Option<usize>, usize> = BTreeMap::new();
                for row in &packed {
                    let count = available.entry(self.frame_of(row)).or_insert(0_usize);
                    let Some(next) = count.checked_add(1_usize) else {
                        return false;
                    };
                    *count = next;
                }
                compact.iter().all(|row| {
                    let Some(count) = available.get_mut(&self.frame_of(row)) else {
                        return false;
                    };
                    let Some(next) = count.checked_sub(1_usize) else {
                        return false;
                    };
                    *count = next;
                    true
                })
            })
    }
}

pub(crate) fn packed_reading_chosen(payload: &[u8]) -> bool {
    RowReadings::new(payload).packed_chosen()
}

fn rows_and_packed_readings(
    payload: &[u8],
    boundary_types: &[BoundaryType],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    let readings = RowReadings::new(payload);
    let (compact_rows, compact_overfull) = readings.kept(&readings.compact.rows, boundary_types);
    let (packed_rows, packed_overfull) = readings.kept(&readings.packed.rows, boundary_types);
    let (kept, kept_rows, other_rows, repeated, overfull) = if readings.packed_chosen() {
        let repeated = &readings.packed.repeated;
        (
            KeptRowReading::Packed,
            packed_rows,
            compact_rows,
            repeated,
            packed_overfull,
        )
    } else {
        let repeated = &readings.compact.repeated;
        (
            KeptRowReading::Compact,
            compact_rows,
            packed_rows,
            repeated,
            compact_overfull,
        )
    };
    let per_frame = |rows: Vec<&SurfaceRow>, kept| {
        let mut replaced = BTreeMap::<Option<usize>, usize>::new();
        for row in rows {
            let count = replaced.entry(readings.frame_of(row)).or_default();
            let Some(next) = count.checked_add(1_usize) else {
                break;
            };
            *count = next;
        }
        replaced
            .into_iter()
            .map(move |(frame_start, replaced)| PackedRowReading {
                frame_start,
                kept,
                replaced,
            })
    };
    let replaced = other_rows
        .iter()
        .filter(|row| !kept_rows.contains(row) && !repeated.contains(row))
        .collect();
    let repeated = repeated
        .iter()
        .filter(|row| boundary_types.contains(&row.boundary_type))
        .collect();
    let readings = per_frame(replaced, kept)
        .chain(per_frame(repeated, KeptRowReading::Neither))
        .chain(overfull)
        .collect();
    (kept_rows, readings)
}

pub(crate) fn rows_with_packed_readings(
    payload: &[u8],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    rows_and_packed_readings(payload, BOUNDARY_TYPES)
}

pub(crate) fn cross_section_rows_with_packed_readings(
    payload: &[u8],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    rows_and_packed_readings(payload, &[BoundaryType::Code00, BoundaryType::Code06])
}

/// The fields of a payload that bound its rows in every row reading.
struct RowFields {
    frames: Vec<SurfaceArrayFrame>,
    labels: Vec<usize>,
    /// The bytes that prototype parameters own.
    parameters: Vec<Range<usize>>,
    /// The bytes from a parameter that a compound close truncates to the next
    /// named record.
    parameter_gaps: Vec<Range<usize>>,
}

impl RowFields {
    fn new(payload: &[u8]) -> Self {
        let mut parameters = Vec::new();
        let mut parameter_gaps = Vec::new();
        for parameter in named_prototype_frames(payload)
            .into_iter()
            .flat_map(|frame| frame.parameters)
        {
            parameters.push(parameter.value_offset..parameter.value_end);
            if parameter.filter_end > parameter.value_end {
                parameter_gaps.push(parameter.value_offset..parameter.filter_end);
            }
        }
        Self {
            frames: surface_array_frames(payload).collect(),
            labels: row_prefix::frame_label_offsets(payload),
            parameters: disjoint_spans(parameters),
            parameter_gaps: disjoint_spans(parameter_gaps),
        }
    }
}

/// The same bytes as `spans`, as disjoint spans in offset order.
fn disjoint_spans(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.sort_unstable_by_key(|span| span.start);
    spans.dedup_by(|next, previous| {
        let joined = next.start <= previous.end;
        if joined {
            previous.end = previous.end.max(next.end);
        }
        joined
    });
    spans
}

struct RowCandidate {
    row: SurfaceRow,
    /// The row starts where [`row_prefix::id_anchored`] lets a row start. Its
    /// header owns the bytes up to `header_end`.
    anchored: bool,
    header_end: usize,
}

fn row_candidates(
    payload: &[u8],
    reading: row_prefix::RowReading,
    fields: &RowFields,
) -> RowCandidates {
    let mut result = Vec::new();
    let mut namespace_start = 0;
    while let Some(array) = find(payload, b"srf_array\0", namespace_start) {
        let Some(start) = array.checked_add(b"srf_array\0".len()) else {
            break;
        };
        let end = find(payload, b"srf_array\0", start).unwrap_or(payload.len());
        namespace_start = start;
        let value = |label: &[u8]| {
            find_in(payload, label, start, end).and_then(|at| {
                row_prefix::named_row_field(payload, at.checked_add(label.len())?, end, reading)
                    .map(|value| (value, at))
            })
        };
        let typed_kind = find_in(payload, b"geom_type\0", start, end)
            .and_then(|at| payload.get(at.checked_add(b"geom_type\0".len())?))
            .and_then(|byte| SurfaceKind::from_byte(*byte));
        if let (Some((id, id_offset)), Some(kind), Some((feature_id, _)), Some((next_surface, _))) = (
            value(b"geom_id\0"),
            typed_kind,
            value(b"feat_id\0"),
            value(b"next_geom_ptr\0"),
        ) {
            let Some(orientation) = find_in(payload, b"orient\0", start, end)
                .and_then(|at| payload.get(at.checked_add(b"orient\0".len())?))
                .copied()
                .filter(|byte| matches!(byte, 0x01 | 0xf6))
            else {
                continue;
            };
            let Some(boundary_type) = find_in(payload, b"boundary_type\0", start, end)
                .and_then(|at| payload.get(at.checked_add(b"boundary_type\0".len())?))
                .copied()
                .and_then(BoundaryType::from_byte)
            else {
                continue;
            };
            result.push(RowCandidate {
                row: SurfaceRow {
                    id,
                    kind,
                    feature_id,
                    reversed: orientation == 0xf6,
                    boundary_type,
                    next_surface,
                    offset: id_offset,
                },
                anchored: true,
                header_end: id_offset,
            });
        }
    }
    let RowFields { frames, labels, .. } = fields;
    for type_offset in 1..payload.len() {
        let Some(kind) = SurfaceKind::from_byte(payload[type_offset]) else {
            continue;
        };
        let limit = labels
            .get(labels.partition_point(|label| *label <= type_offset))
            .copied()
            .unwrap_or(payload.len());
        let containing_frame_start = frame_containing(frames, type_offset, |frame| &frame.span)
            .map(|frame| frame.span.start);
        let short = id_ending_at(payload, type_offset);
        let anchored =
            |start: usize| row_prefix::id_anchored(payload, start, containing_frame_start);
        let packed = containing_frame_start
            .filter(|_| reading == row_prefix::RowReading::Packed)
            .and_then(|lower| row_prefix::packed_id_ending_at(payload, type_offset, lower))
            .filter(|(_, start)| {
                anchored(*start) && !short.is_some_and(|(_, short)| anchored(short))
            });
        let Some((id, id_start)) = packed.or(short) else {
            continue;
        };
        let Some(prefix) = row_prefix::row_prefix(payload, type_offset, limit, reading) else {
            continue;
        };
        result.push(RowCandidate {
            row: SurfaceRow {
                id,
                kind,
                feature_id: prefix.feature_id,
                reversed: prefix.reversed,
                boundary_type: prefix.boundary_type,
                next_surface: prefix.next_surface,
                offset: id_start,
            },
            anchored: anchored(id_start),
            header_end: prefix.end,
        });
    }
    result
        .as_mut_slice()
        .sort_by_key(|candidate| candidate.row.offset);
    result.dedup_by_key(|candidate| candidate.row.offset);
    result.retain(|candidate| {
        frame_containing(&fields.parameters, candidate.row.offset, |span| span).is_none()
    });
    if !fields.frames.is_empty() {
        result.retain(|candidate| {
            frame_containing(&fields.frames, candidate.row.offset, |frame| &frame.span).is_some()
        });
    }
    let mut owned_to = 0;
    result.retain(|candidate| {
        if candidate.anchored {
            owned_to = candidate.header_end.max(owned_to);
        }
        candidate.anchored || candidate.row.offset >= owned_to
    });
    if !fields.parameter_gaps.is_empty() {
        let overfull = frames
            .iter()
            .filter(|frame| {
                result
                    .iter()
                    .filter(|candidate| frame.span.contains(&candidate.row.offset))
                    .count()
                    > frame.count
            })
            .map(|frame| frame.span.clone())
            .collect::<Vec<_>>();
        result.retain(|candidate| {
            frame_containing(&overfull, candidate.row.offset, |span| span).is_none()
                || frame_containing(&fields.parameter_gaps, candidate.row.offset, |span| span)
                    .is_none()
        });
    }
    let unique_ids =
        cadmpeg_core::decode::unique_keys(result.iter().map(|candidate| candidate.row.id));
    let anchors = result.iter().filter(|candidate| candidate.anchored);
    let unique_anchors = cadmpeg_core::decode::unique_keys(anchors.map(|anchor| anchor.row.id));
    let mut repeated = Vec::new();
    let mut rows = Vec::new();
    for RowCandidate { row, anchored, .. } in result {
        if unique_ids.contains(&row.id) || (anchored && unique_anchors.contains(&row.id)) {
            rows.push(row);
        } else if anchored {
            repeated.push(row);
        }
    }
    RowCandidates { rows, repeated }
}

const PROTOTYPE_PARAMETER_NAMES: &[&str] = &[
    "local_sys",
    "radius",
    "radius1",
    "radius2",
    "half_angle",
    "i_pnts",
    "i_points",
    "c_pnts",
    "tangts",
    "end_tangts",
    "end_u_tangts",
    "end_v_tangts",
    "end_uv_deriv",
    "u_params",
    "v_params",
    "params",
    "ctr_spline",
    "tan_spline",
    "par_v_0",
    "par_v_1",
    "offset_type",
    "parent_feats",
    "frst_cntr_ptr",
    "frst_cntr_crv_hdr_ptr",
    "trv",
    "envlp",
    "outline",
    "next_cntr_ptr",
    "srf_flip_dat",
    "id",
    "type",
    "flip",
    "tan_cond",
    "degree",
    "dum_array",
    "data_dbls",
    "data_type",
];

fn prototype_parameter_allowed(family: &SurfacePrototypeFamily, name: &str) -> bool {
    PROTOTYPE_PARAMETER_NAMES.contains(&name)
        && !(matches!(family, SurfacePrototypeFamily::Torus(_))
            && matches!(name, "i_pnts" | "i_points" | "c_pnts"))
}

fn named_surface_value(
    ctx: &DecodeContext<'_>,
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    walked: Option<Vec<ScalarTokenSlot>>,
    cache: &scalar::ScalarCache,
    record: &dyn std::fmt::Display,
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<SurfaceNamedValue, CodecError> {
    let mut refusal = ScalarBodyRefusal::default();
    if let Some(value) =
        parsed_named_surface_value(ctx, family, name, body, walked, cache, &mut refusal)
            .transpose()?
    {
        return Ok(value);
    }
    if let Some(reason) = refusal.reason() {
        refusals.note(record, &format_args!("named field `{name}` {reason}"));
    }
    Ok(SurfaceNamedValue::Opaque(body.to_vec()))
}

fn parsed_named_surface_value(
    ctx: &DecodeContext<'_>,
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    walked: Option<Vec<ScalarTokenSlot>>,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Result<SurfaceNamedValue, CodecError>> {
    if body.is_empty() {
        return Some(Ok(SurfaceNamedValue::Empty));
    }
    let radius_field = matches!(name, "radius" | "radius1" | "radius2");
    let scalar_field =
        radius_field || matches!(name, "par_v_0" | "par_v_1") || name == "half_angle";
    let compact_integer_field = matches!(
        name,
        "id" | "type"
            | "tan_cond"
            | "degree"
            | "frst_cntr_ptr"
            | "frst_cntr_crv_hdr_ptr"
            | "trv"
            | "next_cntr_ptr"
            | "data_type"
    );
    if scalar_field && body == [0x18] {
        return Some(
            ctx.alloc_filled(1, 0.0, "creo zero surface scalar")
                .map(SurfaceNamedValue::ScalarSequence),
        );
    }
    let to_the_end = |start| {
        let (value, end) = compact_int(body, start)?;
        (end == body.len()).then_some(Ok(SurfaceNamedValue::CompactInt(value)))
    };
    if name == "flip" {
        return (body.first() == Some(&0xf1))
            .then(|| to_the_end(1))
            .flatten();
    }
    if name == "offset_type" {
        let (value, separator) = compact_int(body, 0)?;
        let reference = body.get(separator..)?.strip_prefix(&[0xf1])?;
        let (id, end) = psb::entity_ref(reference, 0)?;
        return (id != 0 && end == reference.len())
            .then_some(Ok(SurfaceNamedValue::CompactInt(value)));
    }
    if body.first() == Some(&psb::token::ARRAY_OPEN) {
        if let Some((count, Some((start_id, _)), next)) = psb::array_count_and_entity_ref(body, 0) {
            if body.get(next) == Some(&psb::token::ARRAY_CLOSE) {
                if let Some(end_id) = start_id.checked_add(count) {
                    let mut references = Vec::new();
                    references.extend(start_id..end_id);
                    return Some(Ok(SurfaceNamedValue::ContiguousEntityReferences(
                        references,
                    )));
                }
            }
        }
        if let Some((count, values_start)) = compact_int(body, 1) {
            if matches!(name, "u_params" | "v_params") {
                let remaining = body.get(values_start..)?;
                bounded_len(u64::from(count), 1, remaining.len())?;
                let extent = arrays::CountedScalars::extent(count)?;
                if matches!(family, SurfacePrototypeFamily::Spline(_)) {
                    let values = spline_frame_scalar_slots(ctx, remaining, extent.len(), refusal)?;
                    let values = match values {
                        Ok(values) => values,
                        Err(error) => return Some(Err(error)),
                    };
                    return arrays::CountedScalars::from_values(extent, values)
                        .map(|array| Ok(SurfaceNamedValue::CountedScalarArray(array)));
                }
                let slots = named_spline_scalar_slots(
                    family,
                    name,
                    remaining,
                    extent.len(),
                    cache,
                    refusal,
                )?;
                return arrays::CountedScalars::from_tokens(extent, slots)
                    .map(|array| Ok(SurfaceNamedValue::CountedScalarArray(array)));
            }
            let length = usize::try_from(count).ok()?;
            let parents = name == "parent_feats";
            let integers = if parents {
                Some(psb::int_run(
                    body,
                    values_start,
                    length,
                    psb::packed_compact_int,
                )?)
            } else {
                psb::int_run(body, values_start, length, compact_int)
            };
            if let Some((values, end)) = integers {
                if end == body.len() || parents && parent_feature_array_trailer(&body[end..]) {
                    return Some(Ok(SurfaceNamedValue::CompactIntArray(values)));
                }
            }
            if name == "params" {
                let remaining = admitted_counted_parameter_body(body, values_start, count)?;
                let extent = arrays::CountedScalars::extent(count)?;
                let slots = counted_parameter_scalar_slots(remaining, extent.len(), cache)?;
                return arrays::CountedScalars::from_tokens(extent, slots)
                    .map(|array| Ok(SurfaceNamedValue::CountedScalarArray(array)));
            }
        }
    }
    if let Some(header) = scalar::dimensioned_scalar_header(body) {
        let scalar::DimensionedScalarHeader {
            dimensions,
            count,
            slot_count,
            values_start,
        } = header;
        let remaining = scalar::admitted_scalar_body(body, values_start, slot_count)?;
        let extent = arrays::DimensionedScalars::extent(dimensions, count)?;
        let spline_field = matches!(
            name,
            "i_pnts"
                | "i_points"
                | "end_u_tangts"
                | "end_v_tangts"
                | "end_uv_deriv"
                | "tangts"
                | "end_tangts"
        );
        let array = if spline_field {
            if matches!(family, SurfacePrototypeFamily::Spline(_))
                && matches!(
                    name,
                    "i_points" | "end_u_tangts" | "end_v_tangts" | "end_uv_deriv"
                )
            {
                let values = match spline_frame_scalar_slots(ctx, remaining, slot_count, refusal)? {
                    Ok(values) => values,
                    Err(error) => return Some(Err(error)),
                };
                arrays::DimensionedScalars::from_values(extent, values)?
            } else if let Some((grouped, _)) = (name == "end_tangts" && slot_count == 6)
                .then(|| scalar::decode_grouped_frame_scalars_prefix::<6>(remaining))
                .flatten()
                .filter(|(_, end)| *end == remaining.len())
            {
                let mut values = match ctx.alloc_filled(6, None, "creo grouped end_tangts") {
                    Ok(values) => values,
                    Err(error) => return Some(Err(error)),
                };
                for (value, scalar) in values.iter_mut().zip(grouped.get()) {
                    *value = Some(scalar);
                }
                arrays::DimensionedScalars::from_values(extent, values)?
            } else {
                let slots = match walked {
                    Some(slots) => slots,
                    None => named_spline_scalar_slots(
                        family, name, remaining, slot_count, cache, refusal,
                    )?,
                };
                arrays::DimensionedScalars::from_tokens(extent, slots)?
            }
        } else if name == "local_sys" {
            let compact_plane = (matches!(family, SurfacePrototypeFamily::Plane)
                && slot_count == 12)
                .then(|| scalar::decode_compact_plane_rotation(remaining, cache))
                .flatten();
            let cylinder_rotation = (matches!(
                family,
                SurfacePrototypeFamily::Cylinder | SurfacePrototypeFamily::Torus(_)
            ) && slot_count == 12)
                .then(|| scalar::decode_cylinder_rotation_prefix(remaining, cache))
                .flatten()
                .filter(|(_, end)| {
                    *end == remaining.len() || remaining.get(*end..) == Some(&[0xe1])
                })
                .map(|(values, _)| Ok(values));
            let compact_rotation = compact_plane.or(cylinder_rotation);
            let values = if let Some(rotation) = compact_rotation {
                match rotation {
                    Ok(values) => {
                        let mut slots = match ctx.alloc_filled(
                            slot_count,
                            None,
                            "creo compact surface local system",
                        ) {
                            Ok(slots) => slots,
                            Err(error) => return Some(Err(error)),
                        };
                        for (slot, value) in slots.iter_mut().zip(values.get()) {
                            *slot = Some(value);
                        }
                        slots
                    }
                    Err(reason) => {
                        refusal.state(reason.to_owned());
                        return None;
                    }
                }
            } else if let Some((matrix, _)) = (dimensions == 4 && count == 3)
                .then(|| scalar::decode_grouped_frame_local_system_prefix(remaining))
                .flatten()
                .filter(|(_, end)| *end == remaining.len())
            {
                let mut values = match ctx.alloc_filled(12, None, "creo grouped local system") {
                    Ok(values) => values,
                    Err(error) => return Some(Err(error)),
                };
                for (value, scalar) in values.iter_mut().zip(matrix.get()) {
                    *value = Some(scalar);
                }
                values
            } else if dimensions == 4
                && count == 3
                && scalar::axis_unit_matrix_body(remaining, cache)
            {
                let Some(matrix) = scalar::axis_unit_matrix_slots(remaining, cache) else {
                    refusal.state("has no complete right-handed unit matrix".to_string());
                    return None;
                };
                let mut values = match ctx.alloc_filled(12, None, "creo named unit matrix") {
                    Ok(values) => values,
                    Err(error) => return Some(Err(error)),
                };
                for (value, scalar) in values.iter_mut().zip(matrix.get()) {
                    *value = Some(scalar);
                }
                values
            } else {
                sequential_named_local_system_slots(remaining, slot_count, cache, refusal)?
            };
            arrays::DimensionedScalars::from_values(extent, values)?
        } else if name == "envlp" {
            let values = envelope_scalar_slots(remaining, slot_count, refusal)?;
            arrays::DimensionedScalars::from_values(extent, values)?
        } else {
            let values = scalar_slots(remaining, slot_count, cache, refusal)?;
            arrays::DimensionedScalars::from_values(extent, values)?
        };
        return Some(Ok(SurfaceNamedValue::ScalarArray(array)));
    }
    if compact_integer_field {
        return to_the_end(0);
    }
    if let Some((values, _)) = named_scalar_sequence(name, body, cache) {
        return Some(Ok(SurfaceNamedValue::ScalarSequence(values)));
    }
    (!scalar_field).then(|| to_the_end(0)).flatten()
}

fn named_scalar_sequence(
    name: &str,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(Vec<f64>, usize)> {
    let radius_field = matches!(name, "radius" | "radius1" | "radius2");
    let parameter_bound_field = matches!(name, "par_v_0" | "par_v_1");
    let mut values = Vec::new();
    let mut cursor = 0;
    while cursor < body.len() {
        if matches!(body[cursor], 0xe0..=0xe3 | 0xf1 | 0xf7 | 0xfb) {
            break;
        }
        let decoded = if radius_field && matches!(body[cursor], 0x0d | 0x0e) {
            Some((
                if body[cursor] == 0x0d { 0.25 } else { 0.5 },
                cursor.checked_add(1_usize)?,
            ))
        } else if name == "half_angle" {
            scalar::decode_positive_dict(body, cursor)
                .or_else(|| {
                    let head = *body.get(cursor)?;
                    scalar::dict_head(head).and_then(|dict| scalar::ieee7_dict(body, cursor, dict))
                })
                .filter(|(value, _)| ApexConeHalfAngle::new(value.abs()).is_some())
        } else if radius_field {
            scalar::decode_named_surface_radius(body, cursor, cache)
        } else if parameter_bound_field {
            scalar::decode_named_positive_dict_scalar(body, cursor, cache)
        } else {
            scalar::decode_in_lane(body, cursor, cache)
        };
        let Some((value, next)) = decoded else {
            values.clear();
            break;
        };
        values.push(value);
        cursor = next;
    }
    (!values.is_empty()).then_some((values, cursor))
}

#[derive(Debug)]
struct NamedPrototypeParameterRange<'a> {
    name: &'a str,
    offset: usize,
    value_offset: usize,
    value_end: usize,
    filter_end: usize,
    /// The slots that the walk for the value length read, when the value ends
    /// where that walk stopped.
    walked: Option<Vec<ScalarTokenSlot>>,
}

fn next_named_record_header(payload: &[u8], from: usize, end: usize) -> Option<usize> {
    let limit = end.min(payload.len());
    let mut cursor = from;
    while cursor < limit {
        let offset = payload
            .get(cursor..limit)?
            .iter()
            .position(|byte| *byte == psb::token::NAMED_RECORD)?;
        let at = cursor.checked_add(offset)?;
        if named_record_length(payload, at)
            .is_some_and(|length| at.checked_add(length).is_some_and(|end| end <= limit))
        {
            return Some(at);
        }
        cursor = at.checked_add(1_usize)?;
    }
    None
}

#[derive(Debug)]
struct NamedPrototypeFrame<'a> {
    family: SurfacePrototypeFamily,
    offset: usize,
    parameters: Vec<NamedPrototypeParameterRange<'a>>,
}

struct LossyPrototypeName<'a>(&'a [u8]);

impl std::fmt::Display for LossyPrototypeName<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut remaining = self.0;
        loop {
            match std::str::from_utf8(remaining) {
                Ok(valid) => return formatter.write_str(valid),
                Err(error) => {
                    let valid = std::str::from_utf8(&remaining[..error.valid_up_to()])
                        .map_err(|_| std::fmt::Error)?;
                    formatter.write_str(valid)?;
                    formatter.write_str("\u{fffd}")?;
                    let invalid = match error.error_len() {
                        Some(len) => len,
                        None => remaining
                            .len()
                            .checked_sub(error.valid_up_to())
                            .ok_or(std::fmt::Error)?,
                    };
                    let skip = error
                        .valid_up_to()
                        .checked_add(invalid)
                        .ok_or(std::fmt::Error)?;
                    remaining = remaining.get(skip..).ok_or(std::fmt::Error)?;
                }
            }
        }
    }
}

fn named_prototype_frames(payload: &[u8]) -> Vec<NamedPrototypeFrame<'_>> {
    named_prototype_frames_cached(&scalar::ScalarCache::from_section(payload), payload)
}

fn named_prototype_frames_cached<'a>(
    cache: &scalar::ScalarCache,
    payload: &'a [u8],
) -> Vec<NamedPrototypeFrame<'a>> {
    let mut frames = Vec::new();
    let mut record_terminators = [
        b"srf_prim_ptr\0".as_slice(),
        b"\xe0\x00entity_ptr(",
        b"crv_array\0",
        b"lo_array\0",
        b"qlt_array\0",
    ]
    .map(|terminator| ForwardFind::new(payload, terminator));
    for (record_start, family_bytes, close) in named_prototype_headers(payload) {
        let family = match std::str::from_utf8(family_bytes) {
            Ok(name) => SurfacePrototypeFamily::from_known_name(name)
                .unwrap_or_else(|| SurfacePrototypeFamily::Other(name.to_owned())),
            Err(_) => {
                SurfacePrototypeFamily::Other(format!("{}", LossyPrototypeName(family_bytes)))
            }
        };
        let Some(body_start) = close.checked_add(2_usize) else {
            continue;
        };
        let mut record_end = find(payload, b"srf_prim_ptr(", body_start).unwrap_or(payload.len());
        for terminator in &mut record_terminators {
            if let Some(at) = terminator.at_or_after(body_start) {
                record_end = record_end.min(at);
            }
        }
        let Some(body_slice) = payload.get(body_start..record_end) else {
            continue;
        };
        let mut tokens = psb::tokens(body_slice)
            .filter(|token| token.kind == psb::TokenKind::NamedRecord)
            .peekable();
        let mut named = Vec::new();
        for token_offset in body_start..record_end {
            let Some(length) = named_record_length(payload, token_offset) else {
                continue;
            };
            let Some(relative) = token_offset.checked_sub(body_start) else {
                continue;
            };
            while tokens.next_if(|token| token.offset < relative).is_some() {}
            let on_token = tokens
                .peek()
                .is_some_and(|token| token.offset == relative && token.length == length);
            let Some(name_start) = token_offset.checked_add(2_usize) else {
                continue;
            };
            let Some(name_end) = token_offset
                .checked_add(length)
                .and_then(|end| end.checked_sub(1_usize))
            else {
                continue;
            };
            let allowed_name = payload
                .get(name_start..name_end)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .is_some_and(|name| prototype_parameter_allowed(&family, name));
            if on_token || allowed_name {
                named.push((token_offset, length));
            }
        }
        let mut owned_scalar_end = body_start;
        let mut named_with_len = Vec::new();
        for (token_offset, token_length) in named {
            if token_offset < owned_scalar_end {
                continue;
            }
            let Some(name_start) = token_offset.checked_add(2_usize) else {
                continue;
            };
            let Some(value_offset) = token_offset.checked_add(token_length) else {
                continue;
            };
            let Some(name_end) = value_offset.checked_sub(1_usize) else {
                continue;
            };
            let mut vector = None;
            if let Some(name) = payload
                .get(name_start..name_end)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
            {
                if prototype_parameter_allowed(&family, name) {
                    vector = named_vector_scalar_body(
                        &family,
                        name,
                        &payload[value_offset..record_end],
                        cache,
                    );
                    if let Some(end) = vector
                        .as_ref()
                        .and_then(|(length, _)| value_offset.checked_add(*length))
                    {
                        owned_scalar_end = end;
                    }
                }
            }
            named_with_len.push((token_offset, token_length, vector));
        }
        let mut parameters = Vec::new();
        let starts: Vec<usize> = named_with_len.iter().map(|(start, _, _)| *start).collect();
        for (position, (token_offset, token_length, vector)) in
            named_with_len.into_iter().enumerate()
        {
            let Some(name_start) = token_offset.checked_add(2_usize) else {
                continue;
            };
            let Some(value_offset) = token_offset.checked_add(token_length) else {
                continue;
            };
            let Some(name_end) = value_offset.checked_sub(1_usize) else {
                continue;
            };
            let Some(name) = payload
                .get(name_start..name_end)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
            else {
                continue;
            };
            if !prototype_parameter_allowed(&family, name) {
                continue;
            }
            let next_position = position.checked_add(1_usize);
            let mut value_end = next_position
                .and_then(|pos| starts.get(pos))
                .map_or(record_end, |next| *next);
            let field_end = value_end;
            let mut truncated_at_close = false;
            let scalar_body = payload.get(value_offset) == Some(&psb::token::SCALAR_BODY);
            if let Some(&(length, _)) = vector.as_ref() {
                let Some(end) = value_offset.checked_add(length) else {
                    continue;
                };
                value_end = end;
            } else if !scalar_body {
                let scalar_sequence = matches!(
                    name,
                    "radius" | "radius1" | "radius2" | "par_v_0" | "par_v_1" | "half_angle"
                )
                .then(|| {
                    let field = &payload[value_offset..value_end];
                    (name == "radius" && family == SurfacePrototypeFamily::Cylinder)
                        .then(|| cylinder_frame_readers::complete_rows::radius_field_len(field))
                        .flatten()
                        .or_else(|| {
                            named_scalar_sequence(name, field, cache).map(|(_, length)| length)
                        })
                })
                .flatten();
                if let Some(length) = scalar_sequence {
                    let Some(scalar_end) = value_offset.checked_add(length) else {
                        continue;
                    };
                    value_end = scalar_end;
                    if scalar_end < field_end {
                        if let Some(compound_close) = psb::tokens(&payload[scalar_end..field_end])
                            .find(|token| token.kind == psb::TokenKind::CompoundClose)
                        {
                            if let Some(end) = scalar_end.checked_add(compound_close.offset) {
                                value_end = end;
                                truncated_at_close = true;
                            }
                        } else {
                            value_end = field_end;
                        }
                    }
                } else if let Some(compound_close) = psb::tokens(&payload[value_offset..value_end])
                    .find(|token| token.kind == psb::TokenKind::CompoundClose)
                {
                    if let Some(end) = value_offset.checked_add(compound_close.offset) {
                        value_end = end;
                        truncated_at_close = true;
                    }
                }
            }
            let closed_local_system = (scalar_body && name == "local_sys")
                .then(|| {
                    revolution::complete_rows::closed_local_system_len(
                        &payload[value_offset..value_end],
                    )
                })
                .flatten();
            if let Some(length) = closed_local_system {
                let Some(end) = value_offset.checked_add(length) else {
                    continue;
                };
                value_end = end;
                truncated_at_close = true;
            } else if scalar_body {
                let mut bounded = false;
                if name == "envlp" {
                    let Some(field) = payload.get(value_offset..value_end) else {
                        continue;
                    };
                    let closes = |length: &usize| {
                        field.get(*length..).is_some_and(|remaining| {
                            remaining.is_empty()
                                || remaining == [0xe1]
                                || remaining.first() == Some(&psb::token::COMPOUND_CLOSE)
                                || remaining.first() == Some(&psb::token::NAMED_RECORD)
                                || starts_with_prototype_block_close(remaining)
                                || starts_with_named_field_close(remaining)
                        })
                    };
                    if let Some(length) = bounded_envelope_body_len(field).filter(closes) {
                        let Some(end) = value_offset.checked_add(length) else {
                            continue;
                        };
                        value_end = end;
                        bounded = true;
                    }
                }
                if name == "local_sys" {
                    let Some(field) = payload.get(value_offset..value_end) else {
                        continue;
                    };
                    let closes = |length: &usize| {
                        field.get(*length..).is_some_and(|remaining| {
                            remaining.is_empty()
                                || remaining == [0xe1]
                                || remaining.first() == Some(&psb::token::COMPOUND_CLOSE)
                                || starts_with_prototype_block_close(remaining)
                                || starts_with_named_field_close(remaining)
                        })
                    };
                    if let Some(length) = bounded_local_system_body_len(field, cache)
                        .filter(closes)
                        .or_else(|| {
                            (family == SurfacePrototypeFamily::Cylinder)
                                .then(|| {
                                    cylinder_frame_readers::complete_rows::frame_field_len(field)
                                })
                                .flatten()
                                .filter(closes)
                        })
                    {
                        let Some(end) = value_offset.checked_add(length) else {
                            continue;
                        };
                        value_end = end;
                        bounded = true;
                    }
                }
                let body = &payload[value_offset..value_end];
                let close = prototype_block_close(body).or_else(|| {
                    (!bounded && next_position == Some(starts.len()))
                        .then(|| first_prototype_block_close(body))
                        .flatten()
                });
                if let Some(close) = close {
                    let Some(end) = value_offset.checked_add(close) else {
                        continue;
                    };
                    value_end = end;
                } else if !bounded && vector.is_none() {
                    if let Some(compound_close) = psb::tokens(&payload[value_offset..value_end])
                        .find(|token| token.kind == psb::TokenKind::CompoundClose)
                    {
                        let Some(end) = value_offset.checked_add(compound_close.offset) else {
                            continue;
                        };
                        value_end = end;
                        truncated_at_close = true;
                        if let Some(end) = prototype_block_close(&payload[value_offset..value_end])
                            .and_then(|close| value_offset.checked_add(close))
                        {
                            value_end = end;
                        }
                    }
                }
            } else if matches!(name, "u_params" | "v_params")
                && payload.get(value_offset) == Some(&psb::token::ARRAY_OPEN)
            {
                if let Some(end) = prototype_block_close(&payload[value_offset..value_end])
                    .and_then(|close| value_offset.checked_add(close))
                {
                    value_end = end;
                }
            }
            let filter_end = if truncated_at_close {
                next_named_record_header(payload, value_end, record_end).unwrap_or(value_end)
            } else {
                value_end
            };
            parameters.push(NamedPrototypeParameterRange {
                name,
                offset: token_offset,
                value_offset,
                value_end,
                filter_end,
                walked: vector.and_then(|(length, slots)| {
                    (value_offset.checked_add(length) == Some(value_end))
                        .then_some(slots)
                        .flatten()
                }),
            });
        }
        frames.push(NamedPrototypeFrame {
            family,
            parameters,
            offset: record_start,
        });
    }
    frames.as_mut_slice().sort_by_key(|left| left.offset);
    frames
}

fn prototype_block_close(body: &[u8]) -> Option<usize> {
    let trimmed = body
        .strip_suffix(&[psb::token::COMPOUND_CLOSE])
        .unwrap_or(body);
    (0_usize..trimmed.len()).rev().find(|&start| {
        start.checked_add(2_usize).is_some_and(|after| {
            trimmed.get(start..after) == Some(&[0xf1, psb::token::ENTITY_REF])
                && psb::reference_id(trimmed, after)
                    .is_ok_and(|(reference, end)| reference != 0 && end == trimmed.len())
        })
    })
}

/// Whether `body` starts with an `f1 f7 <nonzero reference> e3` prototype block
/// close. The bytes after it belong to the row that owns the prototype and to
/// the rows after that one. The searched range can end before the `e3`.
fn starts_with_prototype_block_close(body: &[u8]) -> bool {
    body.starts_with(&[0xf1, psb::token::ENTITY_REF])
        && psb::reference_id(body, 2).is_ok_and(|(reference, end)| {
            reference != 0
                && body
                    .get(end)
                    .is_none_or(|byte| *byte == psb::token::COMPOUND_CLOSE)
        })
}

/// Whether `body` starts with a structural `f1 f7 <nonzero ref>` or
/// `f2 f7 <nonzero ref>` close terminated by end-of-slice, `e3`, or `e1`.
/// Only called immediately after a complete twelve-slot right-handed `local_sys`
/// frame has been decoded.
fn starts_with_named_field_close(body: &[u8]) -> bool {
    matches!(body.first(), Some(0xf1 | 0xf2))
        && body.get(1) == Some(&psb::token::ENTITY_REF)
        && psb::reference_id(body, 2).is_ok_and(|(reference, end)| {
            reference != 0
                && body
                    .get(end)
                    .is_none_or(|byte| matches!(*byte, psb::token::COMPOUND_CLOSE | 0xe1))
        })
}

/// The start of the first prototype block close in the last field of a
/// prototype.
fn first_prototype_block_close(body: &[u8]) -> Option<usize> {
    (0..body.len()).find(|&start| {
        body.get(start..)
            .is_some_and(starts_with_prototype_block_close)
    })
}

fn bounded_local_system_body_len(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    let scalar::DimensionedScalarHeader {
        slot_count,
        values_start,
        ..
    } = scalar::dimensioned_scalar_header(body)?;
    if slot_count == 12 {
        if let Some((_, consumed)) =
            scalar::decode_grouped_frame_local_system_prefix(&body[values_start..])
        {
            return values_start.checked_add(consumed);
        }
    }
    let mut refusal = ScalarBodyRefusal::default();
    let (_, consumed) = sequential_named_local_system_prefix(
        &body[values_start..],
        slot_count,
        cache,
        &mut refusal,
    )?;
    values_start.checked_add(consumed)
}

pub(crate) fn named_prototype_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Vec<SurfacePrototypeRecord>, CodecError> {
    let cache = scalar::ScalarCache::from_section(payload);
    let mut records = Vec::new();
    for frame in named_prototype_frames_cached(&cache, payload) {
        let mut parameters = Vec::new();
        for range in frame.parameters {
            let body = payload[range.value_offset..range.value_end].to_vec();
            let value = named_surface_value(
                ctx,
                &frame.family,
                range.name,
                &body,
                range.walked,
                &cache,
                &format_args!(
                    "creo surface prototype {} at offset {}",
                    frame.family.name(),
                    frame.offset
                ),
                refusals,
            )?;
            parameters.push(SurfaceNamedParameter {
                name: range.name.to_owned(),
                value,
                body,
                offset: range.offset,
                value_offset: range.value_offset,
            });
        }
        records.push(SurfacePrototypeRecord {
            family: frame.family,
            parameters,
            offset: frame.offset,
        });
    }
    Ok(records)
}

fn parent_feature_array_trailer(body: &[u8]) -> bool {
    let Some(rest) = body.strip_prefix(&[psb::token::ENTITY_REF]) else {
        return false;
    };
    let Ok((class_id, cursor)) = psb::reference_id(rest, 0) else {
        return false;
    };
    let Ok((entity_id, cursor)) = psb::reference_id(rest, cursor) else {
        return false;
    };
    if class_id == 0 || entity_id == 0 {
        return false;
    }
    matches!(&rest[cursor..], [] | [0xe1] | [0xe1, 0xf6, 0xf6])
}

/// The scalars of a cylinder body in prefixed-control form, and the end of the
/// row body: the control field `eb ba <payload3>`, one scalar, `12`, seven
/// scalars and an optional entity reference. The payload can hold a byte that opens a scalar or
/// closes a compound, and in other bodies a scalar follows `eb ba` directly, so
/// only the whole layout selects this form.
fn prefixed_round_scalars(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(Vec<SurfaceParameterScalar>, usize)> {
    (kind == SurfaceKind::Cylinder && body.starts_with(&[0xeb, 0xba])).then_some(())?;
    let mut cursor = 5;
    let mut scalars = Vec::new();
    while scalars.len() < 8 {
        if scalars.len() == 1 {
            (body.get(cursor) == Some(&0x12)).then_some(())?;
            cursor = cursor.checked_add(1_usize)?;
        }
        let (value, end) = decode_row_scalar(kind, body, cursor, cache)?;
        scalars.push(SurfaceParameterScalar {
            value: Some(value),
            raw: body.get(cursor..end)?.to_vec().into(),
            offset: cursor,
        });
        cursor = end;
    }
    let mut row_end = cursor;
    row_end = psb::skip_entity_ref(body, row_end)?;
    (matches!(body.get(row_end), None | Some(&psb::token::COMPOUND_CLOSE))
        || named_record_length(body, row_end).is_some())
    .then_some((scalars, row_end))
}

fn decode_row_scalar(
    kind: SurfaceKind,
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    if kind == SurfaceKind::Plane && body.get(offset) == Some(&0x04) {
        return Some((scalar::named_constant(0x04)?, offset.checked_add(1_usize)?));
    }
    if kind == SurfaceKind::TorusOrSphere {
        scalar::decode_in_torus_row_lane(body, offset, cache)
    } else {
        scalar::decode_in_surface_row_lane(body, offset, cache)
    }
}

fn torus_outline_markers(body: &[u8]) -> impl Iterator<Item = (usize, usize, u32)> + '_ {
    (0_usize..body.len()).filter_map(|offset| {
        let after = offset.checked_add(3_usize)?;
        (body.get(offset..after) == Some(&[0x01, 0x12, 0x50])).then_some(())?;
        let (selector, end) = compact_int(body, after)?;
        Some((offset, end, selector))
    })
}

fn torus_radius_override_layout(body: &[u8]) -> Option<TorusRadiusOverrideLayout> {
    let mut markers = body
        .windows(2)
        .enumerate()
        .filter(|(_, bytes)| *bytes == [0x18, 0x0d]);
    let (offset, _) = markers.next()?;
    markers.next().is_none().then_some(())?;
    let radius2_start = offset.checked_add(2_usize)?;
    let (stored_radius2, radius2_end) = scalar::decode(body, radius2_start)?;
    let radius1_marker = (radius2_end..=radius2_end.checked_add(1_usize)?)
        .find(|candidate| body.get(*candidate) == Some(&0x0e))?;
    let start_lo = radius1_marker.checked_add(1_usize)?;
    let start_hi = radius1_marker.checked_add(2_usize)?;
    let mut radius1_candidates = (start_lo..=start_hi).filter_map(|start| {
        let (value, end) = scalar::decode(body, start)?;
        (end == body.len()).then_some((value, start))
    });
    let (radius1, radius1_start) = radius1_candidates.next()?;
    radius1_candidates.next().is_none().then_some(())?;
    let (radius2, radius2_encoding) =
        if body.get(radius2_end..radius1_start) == Some(&[0x00, 0x0e, 0x01]) {
            (
                stored_radius2 - radius1,
                TorusRadius2Encoding::OuterRingDifference,
            )
        } else {
            (stored_radius2, TorusRadius2Encoding::Direct)
        };
    (radius1.is_finite() && radius1 >= 0.0 && radius2.is_finite() && radius2 > 0.0).then_some(
        TorusRadiusOverrideLayout {
            overrides: TorusRadiusOverrides {
                radius1,
                radius2,
                radius2_encoding,
                offset,
            },
            radius2_start,
            radius2_end,
            radius1_start,
        },
    )
}

fn unique_cone_half_angle_layout(
    body: &[u8],
    accepts_end: impl Fn(usize) -> bool,
) -> Option<ConeHalfAngleLayout> {
    let mut layouts = (0..body.len()).filter_map(|start| {
        let (value, end) = scalar::decode_positive_dict(body, start)?;
        let value = ApexConeHalfAngle::new(value)?;
        accepts_end(end).then_some(ConeHalfAngleLayout { value, start, end })
    });
    let layout = layouts.next()?;
    layouts.next().is_none().then_some(layout)
}

fn terminal_cone_half_angle_layout(body: &[u8]) -> Option<ConeHalfAngleLayout> {
    unique_cone_half_angle_layout(body, |end| end == body.len())
}

fn cone_half_angle_before_close(body: &[u8]) -> Option<ConeHalfAngleLayout> {
    unique_cone_half_angle_layout(body, |end| {
        body.get(end) == Some(&psb::token::COMPOUND_CLOSE)
    })
}

fn scalar_tokens(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Vec<SurfaceParameterScalar> {
    if let Some((scalars, _)) = prefixed_round_scalars(kind, body, cache) {
        return scalars;
    }
    let mut tokens = Vec::new();
    let positional_plane_corners = (kind == SurfaceKind::Plane)
        .then(|| first_coordinate_plane_corner_tokens(body, cache))
        .flatten();
    let mut outline_markers = Vec::new();
    if kind == SurfaceKind::TorusOrSphere {
        for marker in torus_outline_markers(body) {
            outline_markers.push(marker);
        }
    }
    let radius_layout = if kind == SurfaceKind::TorusOrSphere {
        torus_radius_override_layout(body)
    } else {
        None
    };
    let cone_half_angle = if kind == SurfaceKind::Cone {
        terminal_cone_half_angle_layout(body)
    } else {
        None
    };
    let mut cursor = 0;
    while cursor < body.len() {
        if let Some(&(value, start, end)) = positional_plane_corners
            .as_ref()
            .and_then(|corners| corners.iter().find(|(_, start, _)| *start == cursor))
        {
            let raw = body[start..end].to_vec();
            tokens.push(SurfaceParameterScalar {
                value: Some(value),
                raw: (raw).into(),
                offset: start,
            });
            cursor = end;
            continue;
        }
        if let Some((_, end, _)) = outline_markers
            .iter()
            .find(|(offset, _, _)| *offset == cursor)
        {
            cursor = *end;
            continue;
        }
        if let Some(layout) = radius_layout {
            if cursor == layout.overrides.offset {
                cursor = layout.radius2_start;
                continue;
            }
            if cursor == layout.radius2_end {
                cursor = layout.radius1_start;
                continue;
            }
        }
        if let Some(layout) = cone_half_angle {
            if cursor == layout.start {
                let raw = body[layout.start..layout.end].to_vec();
                tokens.push(SurfaceParameterScalar {
                    value: Some(layout.value.get().get()),
                    raw: (raw).into(),
                    offset: layout.start,
                });
                cursor = layout.end;
                continue;
            }
        }
        if let Some((value, next)) = decode_row_scalar(kind, body, cursor, cache) {
            if positional_plane_corners.as_ref().is_some_and(|corners| {
                corners
                    .iter()
                    .any(|(_, start, _)| cursor < *start && next > *start)
            }) {
                let Some(step) = cursor.checked_add(1_usize) else {
                    break;
                };
                cursor = step;
                continue;
            }
            if outline_markers
                .iter()
                .any(|(offset, _, _)| cursor < *offset && next > *offset)
            {
                let Some(step) = cursor.checked_add(1_usize) else {
                    break;
                };
                cursor = step;
                continue;
            }
            if radius_layout.is_some_and(|layout| {
                cursor < layout.overrides.offset && next > layout.overrides.offset
            }) {
                let Some(step) = cursor.checked_add(1_usize) else {
                    break;
                };
                cursor = step;
                continue;
            }
            if cone_half_angle.is_some_and(|layout| cursor < layout.start && next > layout.start) {
                let Some(step) = cursor.checked_add(1_usize) else {
                    break;
                };
                cursor = step;
                continue;
            }
            let raw = body[cursor..next].to_vec();
            tokens.push(SurfaceParameterScalar {
                value: Some(value),
                raw: (raw).into(),
                offset: cursor,
            });
            cursor = next;
        } else {
            let Some(step) = cursor.checked_add(1_usize) else {
                break;
            };
            cursor = step;
        }
    }
    tokens
}

fn first_coordinate_plane_corner_tokens(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<[(f64, usize, usize); 6]> {
    let frame_end = if body.ends_with(&[0xf7, 0x0c]) {
        body.len().checked_sub(2_usize)?
    } else {
        body.len()
    };
    let mut candidates = (0_usize..frame_end).filter_map(|start| {
        (body.get(start.checked_sub(3_usize)?..start) == Some(&[0x00, 0x0c, 0x9a])).then_some(())?;
        let (stored_first_x, first_end) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, start, cache)?;
        (first_end > start && stored_first_x.is_finite() && stored_first_x < 0.0).then_some(())?;
        let (first_y, first_z_start) = scalar::decode_in_surface_row_lane(body, first_end, cache)?;
        let (first_z, second_x_start) =
            scalar::decode_in_surface_row_lane(body, first_z_start, cache)?;
        let (stored_second_x, second_y_start) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, second_x_start, cache)?;
        let (second_y, second_z_start) =
            scalar::decode_in_surface_row_lane(body, second_y_start, cache)?;
        let (second_z, end) = scalar::decode_in_surface_row_lane(body, second_z_start, cache)?;
        (end == frame_end
            && [first_y, first_z, stored_second_x, second_y, second_z]
                .iter()
                .all(|value| value.is_finite())
            && stored_second_x < 0.0
            && second_y_start > second_x_start)
            .then_some(())?;
        Some([
            (-stored_first_x, start, first_end),
            (first_y, first_end, first_z_start),
            (first_z, first_z_start, second_x_start),
            (-stored_second_x, second_x_start, second_y_start),
            (second_y, second_y_start, second_z_start),
            (second_z, second_z_start, end),
        ])
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

fn opaque_spans(body: &[u8], tokens: &[SurfaceParameterScalar]) -> Vec<SurfaceParameterOpaqueSpan> {
    let mut spans = Vec::new();
    let mut cursor = 0;
    for token in tokens {
        if cursor < token.offset {
            let raw = body[cursor..token.offset].to_vec();
            spans.push(SurfaceParameterOpaqueSpan {
                raw: (raw).into(),
                offset: cursor,
            });
        }
        let Some(next) = token.end() else {
            return spans;
        };
        cursor = next;
    }
    if cursor < body.len() {
        let raw = body[cursor..].to_vec();
        spans.push(SurfaceParameterOpaqueSpan {
            raw: (raw).into(),
            offset: cursor,
        });
    }
    spans
}

fn scalar_frames(tokens: &[SurfaceParameterScalar]) -> Vec<SurfaceParameterScalarFrame> {
    let mut frames = Vec::new();
    let mut start = 0;
    while start < tokens.len() {
        let Some(mut end) = start.checked_add(1_usize) else {
            break;
        };
        while end < tokens.len()
            && end.checked_sub(1_usize).and_then(|prev| tokens[prev].end())
                == Some(tokens[end].offset)
        {
            let Some(next) = end.checked_add(1_usize) else {
                break;
            };
            end = next;
        }
        frames.push(SurfaceParameterScalarFrame {
            offset: tokens[start].offset,
            slots: tokens[start..end].to_vec(),
        });
        start = end;
    }
    frames
}

fn terminal_scalar_frame_of<'a>(
    body: &[u8],
    frames: &'a [SurfaceParameterScalarFrame],
) -> Option<&'a SurfaceParameterScalarFrame> {
    let frame = frames.last()?;
    (frame.end() == Some(body.len())).then_some(frame)
}

fn split_cylinder_outline_bounds(
    body: &[u8],
    slots: &[SurfaceParameterScalar],
) -> Option<[[f64; 2]; 2]> {
    let [first_u, first_v, second_u, second_v, orientation] =
        slots.get(slots.len().checked_sub(5)?..)?
    else {
        return None;
    };
    (first_u.end() == Some(first_v.offset)
        && body.get(first_v.end()?..second_u.offset) == Some(&[0x00, 0x0c, 0x98][..])
        && second_u.end() == Some(second_v.offset)
        && second_v.end() == Some(orientation.offset)
        && orientation.raw == [0x0d]
        && orientation.value == Some(-1.0)
        && matches!(body.get(orientation.end()?..), Some([] | [0xf7, 0x17])))
    .then_some(())?;
    let bounds = [
        [first_u.value?, first_v.value?],
        [second_u.value?, second_v.value?],
    ];
    bounds
        .iter()
        .flatten()
        .all(|value| value.is_finite())
        .then_some(bounds)
}

fn named_record_length(body: &[u8], offset: usize) -> Option<usize> {
    (body.get(offset) == Some(&psb::token::NAMED_RECORD)).then_some(())?;
    let field_type = *body.get(offset.checked_add(1_usize)?)?;
    (field_type <= 0x24).then_some(())?;
    let name = body.get(offset.checked_add(2_usize)?..)?;
    let name_len = name.iter().take(96).position(|byte| *byte == 0)?;
    let name = name.get(..name_len)?;
    (!name.is_empty()
        && name[0].is_ascii_alphabetic()
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'(' | b')')))
    .then_some(name_len.checked_add(3_usize)?)
}

fn named_record_boundary(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    if kind == SurfaceKind::Cylinder {
        if let Some((_, _, end)) = cylinder_frame_readers::bounded_rotation_envelope(body, cache) {
            if starts_with_cylinder_prototype(body, end) {
                return Some(end);
            }
        }
    }
    if kind == SurfaceKind::Cylinder {
        if let Some(end) = revolution::named_boundary(body, cache) {
            return Some(end);
        }
    }
    if kind == SurfaceKind::Cylinder {
        if let Some(end) = bends::named_boundary(body, cache) {
            return Some(end);
        }
    }
    let cone_half_angle = if kind == SurfaceKind::Cone {
        terminal_cone_half_angle_layout(body)
    } else {
        None
    };
    let mut cursor = prefixed_round_scalars(kind, body, cache).map_or(0, |(_, end)| end);
    while cursor < body.len() {
        if let Some(layout) = cone_half_angle {
            if cursor == layout.start {
                cursor = layout.end;
                continue;
            }
        }
        if named_record_length(body, cursor).is_some() {
            return Some(cursor);
        }
        if let Some((_, next)) = decode_row_scalar(kind, body, cursor, cache) {
            if cone_half_angle.is_some_and(|layout| cursor < layout.start && next > layout.start) {
                let Some(step) = cursor.checked_add(1_usize) else {
                    break;
                };
                cursor = step;
                continue;
            }
            cursor = next;
        } else {
            let Some(step) = cursor.checked_add(1_usize) else {
                break;
            };
            cursor = step;
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn parameter_records_with_losses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let prototypes = named_prototype_records(ctx, payload, &mut refusals)?;
    parameter_records_for_rows_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        &rows(payload),
        &prototypes,
        None,
        losses,
    )
}

#[cfg(test)]
pub(crate) fn parameter_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    parameter_records_with_losses(ctx, payload, &mut Vec::new())
}

#[derive(Debug, Clone, Copy)]
struct InlineSurfaceEnvelope {
    axial: [f64; 2],
    corners: [[Option<f64>; 3]; 2],
    close: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum InlineSurfaceCarrier {
    Cylinder {
        frame: PositionalCylinderFrame,
        split_bounds: Option<[[f64; 2]; 2]>,
    },
    CylinderBounds([[f64; 2]; 2]),
    Cone(PositionalConeFrame),
    Torus(PositionalTorusFrame),
    Tabulated {
        variant: ExtrusionVariant,
        frame: TabulatedCylinderFrame,
    },
}

#[derive(Debug, Clone, Copy)]
struct InlineSurfaceBody {
    rotation_frame: bool,
    terminal_close: Option<usize>,
    matrix_frame: bool,
    carrier: Option<InlineSurfaceCarrier>,
    ruled: Option<PositionalRuledArcZFrame>,
    rotation_cylinder: bool,
    type26_minor_radius: InlineType26MinorRadius,
    withheld_cone_origin_start: Option<usize>,
}

fn merge_inline_layout(
    sole: &mut Option<InlineSurfaceBody>,
    ambiguous: &mut bool,
    layout: &InlineSurfaceBody,
) {
    match sole {
        None => *sole = Some(*layout),
        Some(previous) => {
            *ambiguous = true;
            if let Some(start) = layout.withheld_cone_origin_start {
                previous.withheld_cone_origin_start = Some(
                    previous
                        .withheld_cone_origin_start
                        .map_or(start, |old| old.min(start)),
                );
            }
        }
    }
}

fn finish_inline_layout(
    sole: Option<&InlineSurfaceBody>,
    ambiguous: bool,
) -> Option<InlineSurfaceBody> {
    let mut layout = *sole?;
    if ambiguous {
        layout.withheld_cone_origin_start?;
        layout.terminal_close = None;
    }
    if layout.withheld_cone_origin_start.is_some() {
        layout.carrier = None;
    }
    Some(layout)
}

const EPS_INLINE_WITNESS: f64 = 1.0e-9;
const EPS_INLINE_FRAME: f64 = 1.0e-8;

/// One complete reading of an inline body: a local system, its family suffix
/// and the offset after them.
struct InlineReading {
    frame: scalar::InlineLocalSystemFrame,
    suffix: [f64; 2],
    end: usize,
}

struct InlineReadings {
    readings: Vec<InlineReading>,
    /// The end of a cone body whose compact image has an unresolved origin.
    withheld_cone_end: Option<usize>,
    /// The search stopped at its bound, so `readings` may miss some.
    capped: bool,
}

/// Every reading of the inline body at the start of `local` that ends where
/// `complete` admits it.
fn inline_readings(
    ctx: &DecodeContext<'_>,
    kind: SurfaceKind,
    local: &[u8],
    cache: &scalar::ScalarCache,
    complete: impl Fn(usize) -> bool,
) -> Result<InlineReadings, CodecError> {
    let systems = scalar::decode_inline_non_plane_local_system_prefix(ctx, local, cache)?;
    let mut capped = systems.capped;
    let withheld_cone_end = systems
        .compact
        .filter(|_| kind == SurfaceKind::Cone)
        .and_then(|frame| unresolved_compact_cone_origin(local, frame, cache))
        .filter(|end| complete(*end));
    let mut frames = systems.explicit;
    if let Some(compact) = systems.compact.filter(|_| withheld_cone_end.is_none()) {
        let directions = compact.values.get();
        let origins = scalar::decode_inline_non_plane_origin_prefix(
            ctx,
            local,
            compact.cursor,
            directions[8],
            cache,
        )?;
        capped |= origins.capped;
        frames.extend(origins.readings.into_iter().filter_map(|(origin, cursor)| {
            let mut values = directions;
            values[9..12].copy_from_slice(&origin);
            Some(scalar::InlineLocalSystemFrame {
                values: cadmpeg_ir::scalar::FiniteVector::new(values)?,
                cursor,
            })
        }));
    }
    let readings = frames
        .into_iter()
        .filter_map(|frame| {
            let (suffix, end) = decode_inline_surface_suffix_at(kind, local, frame.cursor, cache)?;
            complete(end).then_some(InlineReading { frame, suffix, end })
        })
        .collect();
    Ok(InlineReadings {
        readings,
        withheld_cone_end,
        capped,
    })
}

/// What the readings of one bounded inline body establish together.
#[derive(Default)]
struct InlineInterpretations {
    /// The carriers of the readings that form one.
    carriers: Vec<InlineSurfaceCarrier>,
    type26_minor_radius: InlineType26MinorRadius,
    withheld_cone_origin: bool,
    capped: bool,
}

impl InlineInterpretations {
    fn agreed_carrier(&self) -> Option<InlineSurfaceCarrier> {
        all_equal(self.carriers.iter().copied())
    }

    fn layout(
        &self,
        local_start: usize,
        terminal_close: usize,
        carrier: Option<InlineSurfaceCarrier>,
    ) -> InlineSurfaceBody {
        InlineSurfaceBody {
            rotation_frame: false,
            terminal_close: Some(terminal_close),
            matrix_frame: false,
            carrier: carrier.filter(|_| !self.withheld_cone_origin && !self.capped),
            ruled: None,
            rotation_cylinder: false,
            type26_minor_radius: self.type26_minor_radius,
            withheld_cone_origin_start: self.withheld_cone_origin.then_some(local_start),
        }
    }
}

impl InlineReadings {
    /// What the readings establish. The body that they read starts at
    /// `local_start`. `carrier_of` answers nothing for a reading that is not
    /// geometric, and no carrier for a geometric reading that fails the family
    /// invariants or its envelope.
    fn interpret(
        self,
        row: &SurfaceRow,
        local_start: usize,
        losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
        carrier_of: impl Fn(&InlineReading) -> Option<Option<InlineSurfaceCarrier>>,
    ) -> Option<InlineInterpretations> {
        let mut result = InlineInterpretations {
            withheld_cone_origin: self.withheld_cone_end.is_some(),
            capped: self.capped,
            ..InlineInterpretations::default()
        };
        let mut geometric = result.withheld_cone_origin;
        for reading in &self.readings {
            if row.kind == SurfaceKind::TorusOrSphere
                && inline_suffix_frame_directions(reading.frame.values.get()).is_some()
            {
                let [major, minor] = reading.suffix;
                if major.is_finite() && major >= 0.0 && minor.is_finite() && minor > 0.0 {
                    if let (Some(start), Some(end)) = (
                        local_start.checked_add(reading.frame.cursor),
                        local_start.checked_add(reading.end),
                    ) {
                        result.type26_minor_radius.observe(major, minor, start, end);
                    } else {
                        result.type26_minor_radius = InlineType26MinorRadius::Withheld;
                    }
                } else {
                    result.type26_minor_radius = InlineType26MinorRadius::Withheld;
                }
            }
            if let Some(carrier) = carrier_of(reading) {
                geometric = true;
                result.carriers.extend(carrier);
            }
        }
        if self.capped {
            note_inline_readings_capped(row, losses);
            result.type26_minor_radius = InlineType26MinorRadius::Withheld;
        }
        geometric.then_some(result)
    }
}

fn note_inline_readings_capped(
    row: &SurfaceRow,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let loss = crate::loss::CreoLossCode::InlineFrameReadingsCapped.note(format!(
        "Surface {} at byte {} has more local-system readings than the search bound; its carrier stays native because a later reading may differ",
        row.id, row.offset
    ));
    if !losses.contains(&loss) {
        losses.push(loss);
    }
}

fn inline_surface_body(
    ctx: &DecodeContext<'_>,
    row: &SurfaceRow,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    let kind = row.kind;
    if let Some(layout) = revolution::complete_rows::inline_body(kind, body) {
        return Ok(Some(layout));
    }
    if kind == SurfaceKind::Cylinder {
        if let Some((_, layout)) = cylinder_frame_readers::complete_rows::layout(body) {
            return Ok(Some(layout));
        }
    }
    if kind == SurfaceKind::Extrusion(ExtrusionVariant::Linear) {
        if let Some(ruled) = ruled_arc_z::decode_ruled_arc_z_body(body, cache) {
            for (rail, index) in [ruled.frame.first, ruled.frame.second].iter().zip([1, 2]) {
                if rail.arc_z().is_some_and(|arc| arc.end_bound_assumed) {
                    losses.push(crate::loss::CreoLossCode::RuledArcEndBoundAssumed.note(
                        format!(
                            "Surface {} rail {index} assumes t1 = t0 + pi from opposite endpoints and token 11",
                            row.id
                        ),
                    ));
                }
            }
            return Ok(Some(InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: ruled.terminal_close,
                matrix_frame: false,
                carrier: None,
                ruled: Some(ruled.frame),
                rotation_cylinder: false,
                type26_minor_radius: InlineType26MinorRadius::Absent,
                withheld_cone_origin_start: None,
            }));
        }
    }
    if kind == SurfaceKind::Cylinder {
        if let Some((frame, terminal_close)) = bends::inline_body(body, cache) {
            if frame.is_none() {
                let floating = revolution::has_inline_floating_rotation_prefix(body, cache)
                    .then(|| floating_rotation_cylinder_body(body, cache))
                    .flatten();
                if let Some(layout) =
                    floating.or_else(|| revolution::exact_inline_body(body, cache))
                {
                    return Ok(Some(layout));
                }
            }
            return Ok(Some(InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: Some(terminal_close),
                matrix_frame: false,
                carrier: frame.map(|frame| InlineSurfaceCarrier::Cylinder {
                    frame,
                    split_bounds: None,
                }),
                ruled: None,
                rotation_cylinder: true,
                type26_minor_radius: InlineType26MinorRadius::Absent,
                withheld_cone_origin_start: None,
            }));
        }
    }
    if kind == SurfaceKind::Cylinder {
        if let Some(layout) = revolution::inline_body(body, cache) {
            if layout.carrier.is_none() {
                let matrix = cylinder_frame_readers::compact_rotation_cylinder_body(body, cache);
                if matrix.is_some_and(|matrix| matrix.carrier.is_some()) {
                    return Ok(matrix);
                }
            }
            return Ok(Some(layout));
        }
        if revolution::has_inline_floating_rotation_prefix(body, cache) {
            return Ok(None);
        }
    }
    let matrix = (kind == SurfaceKind::Cylinder)
        .then(|| cylinder_frame_readers::compact_rotation_cylinder_body(body, cache))
        .flatten();
    if matrix.is_some_and(|layout| layout.carrier.is_some()) {
        return Ok(matrix);
    }
    let legacy = legacy_inline_surface_body(ctx, row, body, cache, losses)?;
    Ok(if legacy.is_some_and(|layout| layout.carrier.is_some()) {
        legacy
    } else {
        matrix.or(legacy)
    })
}

fn floating_rotation_cylinder_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceBody> {
    let admitted = |layout: &InlineSurfaceBody| layout.carrier.is_some();
    revolution::inline_body(body, cache)
        .filter(admitted)
        .or_else(|| {
            cylinder_frame_readers::compact_rotation_cylinder_body(body, cache).filter(admitted)
        })
}

fn legacy_inline_surface_body(
    ctx: &DecodeContext<'_>,
    row: &SurfaceRow,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    let kind = row.kind;
    let standard_envelope = decode_inline_surface_envelope(kind, body, cache);
    let four_bound_envelope = decode_inline_four_bound_cylinder_envelope(kind, body, cache);
    let referenced_envelope = decode_inline_referenced_cylinder_envelope(kind, body, cache);
    let selector_envelope = decode_inline_selector_cylinder_envelope(kind, body, cache);
    let Some(envelope) = standard_envelope
        .or(four_bound_envelope)
        .or(referenced_envelope)
        .or(selector_envelope)
    else {
        let closed = match kind {
            SurfaceKind::TorusOrSphere => first_closed_torus_frame(body, cache)
                .map(|(frame, close)| (InlineSurfaceCarrier::Torus(frame), close)),
            SurfaceKind::Cylinder => {
                cylinder_frame_readers::first_closed_orthonormal_cylinder_frame(body, cache).map(
                    |(frame, close)| {
                        (
                            InlineSurfaceCarrier::Cylinder {
                                frame,
                                split_bounds: None,
                            },
                            close,
                        )
                    },
                )
            }
            _ => None,
        };
        if let Some((carrier, close)) = closed {
            return Ok(Some(InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: Some(close),
                matrix_frame: false,
                carrier: Some(carrier),
                ruled: None,
                rotation_cylinder: false,
                type26_minor_radius: InlineType26MinorRadius::Absent,
                withheld_cone_origin_start: None,
            }));
        }
        return inline_surface_suffix_body(ctx, row, body, cache, losses);
    };
    let Some(local_start) = envelope.close.checked_add(1) else {
        return Ok(None);
    };
    let mut sole_layout = None;
    let mut ambiguous_layout = false;
    for terminal_close in local_start..body.len() {
        if body.get(terminal_close) != Some(&psb::token::COMPOUND_CLOSE) {
            continue;
        }
        let Some(local) = body.get(local_start..terminal_close) else {
            return Ok(None);
        };
        let found = inline_readings(ctx, kind, local, cache, |end| end == local.len())?.interpret(
            row,
            local_start,
            losses,
            |reading| {
                let directions = inline_frame_directions(reading.frame.values.get())?;
                Some(inline_surface_carrier(kind, envelope, reading, directions))
            },
        );
        let Some(found) = found else {
            continue;
        };
        let layout = found.layout(local_start, terminal_close, found.agreed_carrier());
        merge_inline_layout(&mut sole_layout, &mut ambiguous_layout, &layout);
        if ambiguous_layout && kind != SurfaceKind::Cone {
            return Ok(None);
        }
    }
    if sole_layout.is_some() {
        Ok(finish_inline_layout(sole_layout.as_ref(), ambiguous_layout))
    } else {
        inline_surface_suffix_body(ctx, row, body, cache, losses)
    }
}

fn inline_surface_suffix_body(
    ctx: &DecodeContext<'_>,
    row: &SurfaceRow,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    let kind = row.kind;
    let mut sole_layout = None;
    let mut ambiguous_layout = false;
    let mut discovery_capped = false;
    let mut local_starts = vec![0_usize];
    for (offset, byte) in body.iter().enumerate() {
        if *byte == psb::token::COMPOUND_CLOSE {
            let next = offset
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("surface suffix offset overflow"))?;
            local_starts.push(next);
        }
    }
    for local_start in local_starts {
        let Some(local) = body.get(local_start..) else {
            return Ok(None);
        };
        let ends = |end: usize| local.get(end) == Some(&psb::token::COMPOUND_CLOSE);
        let discovered = inline_readings(ctx, kind, local, cache, ends)?;
        discovery_capped |= discovered.capped;
        let mut terminal_closes = discovered
            .readings
            .iter()
            .map(|reading| reading.end)
            .chain(discovered.withheld_cone_end)
            .collect::<Vec<_>>();
        terminal_closes.sort_unstable();
        terminal_closes.dedup();
        for relative_close in terminal_closes {
            let bounded = &local[..relative_close];
            let found = inline_readings(ctx, kind, bounded, cache, |end| end == bounded.len())?
                .interpret(row, local_start, losses, |reading| {
                    let directions = inline_suffix_frame_directions(reading.frame.values.get())?;
                    Some(inline_surface_suffix_carrier(kind, reading, directions))
                });
            let Some(found) = found else {
                continue;
            };
            let carrier = match inline_suffix_witness(kind, body, local_start, cache) {
                Some(witness) => {
                    inline_suffix_witness_agrees(witness, &found.carriers).then_some(witness)
                }
                None => found.agreed_carrier(),
            };
            let close = local_start
                .checked_add(relative_close)
                .ok_or_else(|| CodecError::malformed("surface suffix close offset overflow"))?;
            let layout = found.layout(local_start, close, carrier);
            merge_inline_layout(&mut sole_layout, &mut ambiguous_layout, &layout);
            if ambiguous_layout && kind != SurfaceKind::Cone {
                return Ok(None);
            }
        }
    }
    if discovery_capped {
        note_inline_readings_capped(row, losses);
        if let Some(layout) = &mut sole_layout {
            layout.type26_minor_radius = InlineType26MinorRadius::Withheld;
        }
    }
    Ok(finish_inline_layout(sole_layout.as_ref(), ambiguous_layout))
}

fn inline_suffix_witness(
    kind: SurfaceKind,
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceCarrier> {
    let prefix_end = local_start.checked_sub(1)?;
    let prefix = body.get(..prefix_end)?;
    match kind {
        SurfaceKind::Cylinder => {
            cylinder_frame_readers::decode_11_10_13_cylinder_witness(prefix, cache)
                .or_else(|| cylinder_frame_readers::decode_held_axis_cylinder_frame(prefix, cache))
                .map(|frame| InlineSurfaceCarrier::Cylinder {
                    frame,
                    split_bounds: None,
                })
        }
        SurfaceKind::Cone => {
            decode_planar_envelope_cone_frame(prefix, cache).map(InlineSurfaceCarrier::Cone)
        }
        _ => None,
    }
}

fn inline_suffix_witness_agrees(
    witness: InlineSurfaceCarrier,
    candidates: &[InlineSurfaceCarrier],
) -> bool {
    if candidates.is_empty() {
        return false;
    }
    match witness {
        InlineSurfaceCarrier::Cylinder { frame: witness, .. } => {
            let matching = candidates
                .iter()
                .filter(|candidate| {
                    let InlineSurfaceCarrier::Cylinder {
                        frame: candidate, ..
                    } = **candidate
                    else {
                        return false;
                    };
                    let axis_dot = dot(witness.frame().axis(), candidate.frame().axis());
                    witness
                        .frame()
                        .origin()
                        .into_iter()
                        .zip(candidate.frame().origin())
                        .all(|(left, right)| inline_close(left, right))
                        && inline_close(witness.radius.get(), candidate.radius.get())
                        && axis_dot.abs() >= 1.0 - EPS_INLINE_FRAME
                })
                .count();
            matching == 1
        }
        InlineSurfaceCarrier::Cone(witness) => candidates.iter().all(|candidate| {
            let InlineSurfaceCarrier::Cone(candidate) = *candidate else {
                return false;
            };
            let axis_dot = dot(witness.frame().axis(), candidate.frame().axis());
            inline_close(
                witness.half_angle.get().get(),
                candidate.half_angle.get().get(),
            ) && axis_dot.abs() >= 1.0 - EPS_INLINE_FRAME
        }),
        InlineSurfaceCarrier::Torus(_)
        | InlineSurfaceCarrier::CylinderBounds(_)
        | InlineSurfaceCarrier::Tabulated { .. } => false,
    }
}

fn decode_inline_surface_envelope(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceEnvelope> {
    let mut cursor = 0;
    let mut values = [0.0; 9];
    for value in &mut values[..2] {
        let (decoded, next) = decode_row_scalar(kind, body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (body.get(cursor) == Some(&0x12)).then_some(())?;
    cursor = cursor.checked_add(1_usize)?;
    for value in &mut values[2..] {
        let (decoded, next) = decode_row_scalar(kind, body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let close = psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE)?;
    Some(InlineSurfaceEnvelope {
        axial: [values[1], values[2]],
        corners: [
            [values[3], values[4], values[5]],
            [values[6], values[7], values[8]],
        ]
        .map(|corner| corner.map(Some)),
        close,
    })
}

fn decode_inline_four_bound_cylinder_envelope(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceEnvelope> {
    (kind == SurfaceKind::Cylinder).then_some(())?;
    let mut cursor = 0;
    let decode_u = |cursor| {
        scalar::decode_positive_dict(body, cursor)
            .or_else(|| decode_row_scalar(kind, body, cursor, cache))
    };
    let decode_v = |cursor: usize| {
        if body.get(cursor) == Some(&0x18) {
            return Some((0.0, cursor.checked_add(1_usize)?));
        }
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
    };
    let (u_low, next) = decode_u(cursor)?;
    cursor = next;
    let (v_low, next) = decode_v(cursor)?;
    cursor = next;
    let (u_high, next) = decode_u(cursor)?;
    cursor = next;
    let (v_high, next) = decode_v(cursor)?;
    cursor = next;
    [u_low, v_low, u_high, v_high]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    (u_high > u_low && v_high != v_low).then_some(())?;

    let directrix_outline = decode_row_scalar(kind, body, cursor, cache).is_none();
    let mut corners = [[0.0; 3]; 2];
    for value in corners.iter_mut().flatten() {
        let (decoded, next) = if directrix_outline {
            let (stored, next) =
                scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
            (-stored, next)
        } else {
            decode_row_scalar(kind, body, cursor, cache)?
        };
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let close = psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE)?;
    Some(InlineSurfaceEnvelope {
        axial: [v_low, v_high],
        corners: corners.map(|corner| corner.map(Some)),
        close,
    })
}

fn decode_inline_selector_cylinder_envelope(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceEnvelope> {
    (kind == SurfaceKind::Cylinder).then_some(())?;
    let selector_end = |cursor: usize| match body.get(cursor..) {
        Some([0x00, 0x11, 0x13, ..]) => cursor.checked_add(3_usize),
        Some([0x11..=0x14 | 0x17 | 0x18 | 0x20, ..]) => cursor.checked_add(1_usize),
        _ => None,
    };
    let decode_coordinate = |cursor: usize| {
        if body.get(cursor) == Some(&0x18) {
            return Some((0.0, cursor.checked_add(1_usize)?));
        }
        let (value, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        let value = -value;
        value.is_finite().then_some((value, next))
    };
    let mut cursor = selector_end(0)?;
    let (first_axial, next) = decode_coordinate(cursor)?;
    cursor = selector_end(next)?;
    let (second_axial, next) = decode_coordinate(cursor)?;
    cursor = next;
    (first_axial != second_axial).then_some(())?;

    let mut corners = [[None; 3]; 2];
    for coordinate in corners.iter_mut().flatten() {
        if matches!(body.get(cursor), Some(0x92 | 0xda)) {
            let next = cursor.checked_add(7_usize)?;
            body.get(cursor..next)?;
            cursor = next;
            continue;
        }
        let (decoded, next) = decode_coordinate(cursor)?;
        *coordinate = Some(decoded);
        cursor = next;
    }
    let close = psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE)?;
    let axial_span = (second_axial - first_axial).abs();
    let spans = std::array::from_fn::<_, 3, _>(|axis| Some(corners[1][axis]? - corners[0][axis]?));
    let mut axial_axes =
        (0..3).filter(|axis| spans[*axis].is_some_and(|span| inline_close(span.abs(), axial_span)));
    let axis_index = axial_axes.next()?;
    axial_axes.next().is_none().then_some(())?;
    let mut radial = (0..3).filter(|axis| *axis != axis_index);
    let radial_axes = [radial.next()?, radial.next()?];
    radial.next().is_none().then_some(())?;
    (radial_axes
        .into_iter()
        .filter(|axis| spans[*axis].is_none())
        .count()
        <= 1)
        .then_some(())?;
    Some(InlineSurfaceEnvelope {
        axial: [first_axial, second_axial],
        corners,
        close,
    })
}

fn decode_inline_referenced_cylinder_envelope(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceEnvelope> {
    (kind == SurfaceKind::Cylinder && body.first() == Some(&0x32)).then_some(())?;
    let (_, mut cursor) = scalar::decode_model_reference_coordinate(body, 0, cache)?;
    let mut bounds = [0.0; 3];
    for value in &mut bounds {
        let (decoded, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    (bounds[0] != bounds[2]).then_some(())?;

    let mut corners = [[0.0; 3]; 2];
    for value in corners.iter_mut().flatten() {
        let (decoded, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let close = psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE)?;
    Some(InlineSurfaceEnvelope {
        axial: [bounds[0], bounds[2]],
        corners: corners.map(|corner| corner.map(Some)),
        close,
    })
}

fn inline_surface_carrier(
    kind: SurfaceKind,
    envelope: InlineSurfaceEnvelope,
    reading: &InlineReading,
    (axis_index, reference_direction): (usize, [f64; 3]),
) -> Option<InlineSurfaceCarrier> {
    let suffix = reading.suffix;
    let values = reading.frame.values.get();
    let axis_index = witnessed_inline_axis_index(envelope, axis_index)?;
    let [.., stored_origin] = local_system_lanes(values);
    let stored_axis_sense = *values.get(6_usize.checked_add(axis_index)?)?;
    let (origin_axis, axis_sense) = solve_inline_axis_endpoint(
        envelope,
        axis_index,
        stored_origin[axis_index],
        stored_axis_sense,
    )?;
    let mut origin = stored_origin;
    origin[axis_index] = origin_axis;
    let mut axis = [0.0; 3];
    axis[axis_index] = axis_sense;

    match kind {
        SurfaceKind::Cylinder => {
            let radius = suffix[0];
            for coordinate in 0..3 {
                if coordinate != axis_index {
                    origin[coordinate] = unique_inline_center(
                        envelope,
                        coordinate,
                        stored_origin[coordinate],
                        radius,
                    )?;
                }
            }
            Some(InlineSurfaceCarrier::Cylinder {
                frame: PositionalCylinderFrame::new(
                    origin,
                    axis,
                    reference_direction,
                    radius,
                    Some((envelope.axial[1] - envelope.axial[0]).abs()),
                )?,
                split_bounds: None,
            })
        }
        SurfaceKind::Cone => {
            let half_angle = ApexConeHalfAngle::new(suffix[0])?;
            let radial_extent = envelope.axial.into_iter().map(f64::abs).fold(0.0, f64::max)
                * half_angle.get().get().tan();
            for coordinate in 0..3 {
                if coordinate != axis_index {
                    origin[coordinate] = unique_inline_center(
                        envelope,
                        coordinate,
                        stored_origin[coordinate],
                        radial_extent,
                    )?;
                }
            }
            Some(InlineSurfaceCarrier::Cone(PositionalConeFrame::new(
                origin,
                axis,
                reference_direction,
                half_angle,
            )?))
        }
        SurfaceKind::TorusOrSphere => {
            let [major_radius, minor_radius] = suffix;
            let radial_extent = major_radius + minor_radius;
            for coordinate in 0..3 {
                if coordinate != axis_index {
                    origin[coordinate] = unique_inline_center(
                        envelope,
                        coordinate,
                        stored_origin[coordinate],
                        radial_extent,
                    )?;
                }
            }
            Some(InlineSurfaceCarrier::Torus(PositionalTorusFrame::new(
                origin,
                axis,
                reference_direction,
                major_radius,
                minor_radius,
            )?))
        }
        _ => None,
    }
}

fn decode_inline_surface_suffix_at(
    kind: SurfaceKind,
    local: &[u8],
    cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 2], usize)> {
    let (values, end) = match kind {
        SurfaceKind::Cylinder | SurfaceKind::Cone => {
            let (value, end) = scalar::decode_inline_surface_suffix_scalar(local, cursor, cache)?;
            ([value, 0.0], end)
        }
        SurfaceKind::TorusOrSphere => {
            let (major, next) = scalar::decode_type26_radius_slot(local, cursor, cache)?;
            let (minor, end) = scalar::decode_type26_radius_slot(local, next, cache)?;
            ([major, minor], end)
        }
        _ => return None,
    };
    Some((values, end))
}

fn inline_surface_suffix_carrier(
    kind: SurfaceKind,
    reading: &InlineReading,
    (axis, ref_direction): ([f64; 3], [f64; 3]),
) -> Option<InlineSurfaceCarrier> {
    let suffix = reading.suffix;
    let [.., origin] = local_system_lanes(reading.frame.values.get());
    match kind {
        SurfaceKind::Cylinder => {
            let radius = suffix[0];
            Some(InlineSurfaceCarrier::Cylinder {
                frame: PositionalCylinderFrame::new(origin, axis, ref_direction, radius, None)?,
                split_bounds: None,
            })
        }
        SurfaceKind::Cone => {
            let half_angle = ApexConeHalfAngle::new(suffix[0])?;
            Some(InlineSurfaceCarrier::Cone(PositionalConeFrame::new(
                origin,
                axis,
                ref_direction,
                half_angle,
            )?))
        }
        SurfaceKind::TorusOrSphere => {
            let [major_radius, minor_radius] = suffix;
            Some(InlineSurfaceCarrier::Torus(PositionalTorusFrame::new(
                origin,
                axis,
                ref_direction,
                major_radius,
                minor_radius,
            )?))
        }
        _ => None,
    }
}

fn orthonormal_inline_frame(slots: [f64; 12]) -> Option<([f64; 3], [f64; 3], f64)> {
    let [first, second, stored_axis, _] = local_system_lanes(slots);
    let first_norm = Vector3::from(first).norm();
    let axis_norm = Vector3::from(stored_axis).norm();
    let frame = Transform::from_columns([first, second, stored_axis].map(Vector3::from))?;
    (frame.rigid_deviation() <= 2.0 * EPS_INLINE_FRAME).then_some(())?;
    Some((
        first.map(|value| value / first_norm),
        stored_axis,
        axis_norm,
    ))
}

fn inline_suffix_frame_directions(slots: [f64; 12]) -> Option<([f64; 3], [f64; 3])> {
    let (reference_direction, stored_axis, axis_norm) = orthonormal_inline_frame(slots)?;
    let axis = stored_axis.map(|value| value / axis_norm);
    Some((axis, reference_direction))
}

fn inline_frame_directions(slots: [f64; 12]) -> Option<(usize, [f64; 3])> {
    let (first, stored_axis, _) = orthonormal_inline_frame(slots)?;
    let mut indices = (0..3).filter(|index| {
        stored_axis[*index].abs() >= 1.0 - EPS_INLINE_FRAME
            && (0..3)
                .filter(|other| *other != *index)
                .all(|other| stored_axis[other].abs() <= EPS_INLINE_FRAME)
    });
    let axis_index = indices.next()?;
    indices.next().is_none().then_some(())?;
    let mut reference_direction = first;
    if reference_direction[axis_index].abs() > EPS_INLINE_FRAME {
        return None;
    }
    reference_direction[axis_index] = 0.0;
    let reference_norm = Vector3::from(reference_direction).norm();
    (reference_norm.is_finite() && reference_norm > EPS_INLINE_WITNESS).then_some(())?;
    reference_direction = reference_direction.map(|value| value / reference_norm);
    Some((axis_index, reference_direction))
}

fn witnessed_inline_axis_index(
    envelope: InlineSurfaceEnvelope,
    hinted_axis: usize,
) -> Option<usize> {
    let axial_span = (envelope.axial[1] - envelope.axial[0]).abs();
    (axial_span.is_finite() && axial_span > EPS_INLINE_WITNESS).then_some(())?;
    let hinted_span = (envelope.corners[1][hinted_axis]? - envelope.corners[0][hinted_axis]?).abs();
    hinted_span.is_finite().then_some(hinted_axis)
}

fn solve_inline_axis_endpoint(
    envelope: InlineSurfaceEnvelope,
    axis_index: usize,
    stored_axis_origin: f64,
    stored_axis_sense: f64,
) -> Option<(f64, f64)> {
    let stored_magnitude = stored_axis_origin.abs();
    let first_corner = envelope.corners[0][axis_index]?;
    let second_corner = envelope.corners[1][axis_index]?;
    let lower = first_corner.min(second_corner);
    let upper = first_corner.max(second_corner);
    let mut direct = [None; 4];
    let mut crosswise = [None; 4];
    let mut containing = [None; 4];
    let mut endpoint_anchored = [None; 4];
    let push_unique = |candidates: &mut [Option<(f64, f64)>; 4], candidate: (f64, f64)| {
        if !candidates.iter().flatten().any(|existing| {
            inline_close(existing.0, candidate.0) && inline_close(existing.1, candidate.1)
        }) {
            if let Some(slot) = candidates.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(candidate);
            }
        }
    };
    for origin_sign in [-1.0, 1.0] {
        for direction in [-1.0, 1.0] {
            let origin = origin_sign * stored_magnitude;
            let first = origin + envelope.axial[0] * direction;
            let second = origin + envelope.axial[1] * direction;
            let candidate = (origin, direction);
            if inline_close(first, first_corner) && inline_close(second, second_corner) {
                push_unique(&mut direct, candidate);
            } else if (inline_close(first, lower) && inline_close(second, upper))
                || (inline_close(first, upper) && inline_close(second, lower))
            {
                push_unique(&mut crosswise, candidate);
            } else {
                let candidate_lower = first.min(second);
                let candidate_upper = first.max(second);
                let scale = candidate_lower
                    .abs()
                    .max(candidate_upper.abs())
                    .max(lower.abs())
                    .max(upper.abs())
                    .max(1.0);
                if candidate_lower <= lower + EPS_INLINE_WITNESS * scale
                    && candidate_upper >= upper - EPS_INLINE_WITNESS * scale
                {
                    push_unique(&mut containing, candidate);
                } else if candidate_lower < upper
                    && candidate_upper > lower
                    && ([first, second].into_iter().any(|endpoint| {
                        inline_close(endpoint, lower) || inline_close(endpoint, upper)
                    }))
                {
                    push_unique(&mut endpoint_anchored, candidate);
                }
            }
        }
    }
    let mut stored_direction = direct
        .iter()
        .chain(&crosswise)
        .chain(&containing)
        .chain(&endpoint_anchored)
        .flatten()
        .filter(|candidate| inline_close(candidate.1, stored_axis_sense))
        .copied();
    if let (Some(candidate), None) = (stored_direction.next(), stored_direction.next()) {
        return Some(candidate);
    }
    for candidates in [direct, crosswise, containing, endpoint_anchored] {
        let mut populated = candidates.into_iter().flatten();
        if let Some(candidate) = populated.next() {
            return populated.next().is_none().then_some(candidate);
        }
    }
    None
}

fn unique_inline_center(
    envelope: InlineSurfaceEnvelope,
    coordinate: usize,
    stored_center: f64,
    radius: f64,
) -> Option<f64> {
    let bounds = envelope.corners.map(|corner| corner[coordinate]);
    if let [None, Some(known)] | [Some(known), None] = bounds {
        let magnitude = stored_center.abs();
        let mut candidates = [-magnitude, magnitude]
            .into_iter()
            .filter(|center| inline_close((known - center).abs(), radius));
        let center = candidates.next()?;
        return candidates
            .all(|candidate| inline_close(candidate, center))
            .then_some(center);
    }
    let [Some(first), Some(second)] = bounds else {
        return None;
    };
    let lower = first.min(second);
    let upper = first.max(second);
    let magnitude = stored_center.abs();
    let mut candidates = [-magnitude, magnitude].into_iter().filter(|center| {
        lower >= center - radius - EPS_INLINE_WITNESS * inline_scale(*center, radius)
            && upper <= center + radius + EPS_INLINE_WITNESS * inline_scale(*center, radius)
    });
    let center = candidates.next()?;
    candidates
        .all(|candidate| inline_close(candidate, center))
        .then_some(center)
}

fn inline_scale(first: f64, second: f64) -> f64 {
    first.abs().max(second.abs()).max(1.0)
}

fn inline_close(first: f64, second: f64) -> bool {
    if !first.is_finite() || !second.is_finite() {
        return false;
    }
    (first - second).abs() <= EPS_INLINE_WITNESS * inline_scale(first, second)
}

/// Counts unresolved surface contour chains across a file and emits one
/// counted [`CreoLossCode::SurfaceContourChainUnresolved`] note.
#[derive(Default)]
pub(crate) struct UnresolvedContourChains {
    count: u64,
    first_message: Option<String>,
}

impl UnresolvedContourChains {
    fn record(
        &mut self,
        row: &SurfaceRow,
        stopped_at: usize,
        kept_count: usize,
        reason: &'static str,
    ) -> Result<(), CodecError> {
        self.count = self
            .count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("unresolved contour chain count overflow"))?;
        if self.first_message.is_none() {
            self.first_message = Some(format!(
                "Surface {} at byte {} contour chain stopped at byte {stopped_at} (kept {kept_count}): {reason}",
                row.id, row.offset
            ));
        }
        Ok(())
    }

    pub(crate) fn finish(self, losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>) {
        if let Some(message) = self.first_message {
            losses.push(
                crate::loss::CreoLossCode::SurfaceContourChainUnresolved
                    .note(message)
                    .with_count(self.count),
            );
        }
    }
}

pub(crate) fn parameter_records_for_rows_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    rows: &[SurfaceRow],
    prototypes: &[SurfacePrototypeRecord],
    mut contours: Option<(&mut Vec<SurfaceContourRecord>, &mut UnresolvedContourChains)>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    let bounds = complete_surface_array_bounds_for_rows(payload, rows);
    let frames = contours
        .as_ref()
        .map(|_| {
            surface_array_frames(payload)
                .map(|frame| frame.span)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut headers = Vec::<(SurfaceRow, usize, usize)>::new();
    for (index, row) in rows.iter().enumerate() {
        let Some(body_start) = positional_body_start(payload, row) else {
            continue;
        };
        if headers
            .last()
            .is_some_and(|(_, previous_body_start, _)| row.offset < *previous_body_start)
        {
            continue;
        }
        headers.push((row.clone(), body_start, index));
    }
    let mut records = Vec::new();
    let mut spline_replays = SplineReplayPrototypes::default();
    let mut fillet_point_count: Option<usize> = None;
    let add_off = |base: usize, rel: usize| {
        base.checked_add(rel)
            .ok_or_else(|| CodecError::malformed("surface body offset overflow"))
    };
    for (index, (row, body_start, row_index)) in headers.iter().enumerate() {
        let next_row = index
            .checked_add(1_usize)
            .and_then(|next| headers.get(next))
            .map_or(payload.len(), |(next, _, _)| next.offset);
        let mut body_end = next_row;
        let mut boundary = if next_row < payload.len() {
            SurfaceBodyBoundary::NextRow
        } else {
            SurfaceBodyBoundary::SectionEnd
        };
        let named_boundary = (row.kind == SurfaceKind::Fillet)
            .then(|| named_record_boundary(row.kind, &payload[*body_start..body_end], cache))
            .flatten();
        let (fillet_carrier, fillet_body_end) = if row.kind == SurfaceKind::Fillet {
            if let Some(relative) = named_boundary {
                let carrier =
                    fillet::decode_named_fillet_prototype_body(&payload[*body_start..body_end]);
                if let Some(ref carrier) = carrier {
                    fillet_point_count = Some(carrier.params.len());
                }
                body_end = add_off(*body_start, relative)?;
                boundary = SurfaceBodyBoundary::NamedRecord;
                (carrier, Some(body_end))
            } else if let Some((carrier, relative_end)) = fillet::decode_positional_fillet_body(
                &payload[*body_start..body_end],
                fillet_point_count,
            ) {
                fillet_point_count = Some(carrier.params.len());
                (Some(carrier), Some(add_off(*body_start, relative_end)?))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let row_spline_close = if fillet_body_end.is_some() {
            None
        } else {
            positional_spline_close(
                payload,
                rows,
                row,
                *body_start..body_end,
                prototypes,
                &mut spline_replays,
                cache,
            )?
        };
        let named_envelope = payload.get(*body_start..next_row).and_then(|body| {
            revolution::complete_rows::envelope_len_before_prototype(row.kind, body)
        });
        let inline = if fillet_body_end.is_none()
            && row_spline_close.is_none()
            && named_envelope.is_none()
        {
            inline_surface_body(ctx, row, &payload[*body_start..body_end], cache, losses)?
        } else {
            None
        };
        let refused_rotation_inline = row.kind == SurfaceKind::Cylinder
            && revolution::has_inline_rotation_prefix(&payload[*body_start..body_end], cache)
            && !inline.is_some_and(|layout| {
                layout.rotation_cylinder
                    || (matches!(layout.carrier, Some(InlineSurfaceCarrier::Cylinder { .. }))
                        && (layout.rotation_frame
                            || layout.matrix_frame
                            || !revolution::has_invalid_inline_angular_domain(
                                &payload[*body_start..body_end],
                                cache,
                            )))
            });
        let mut envelope_close = None;
        if let Some(close) = fillet_body_end {
            body_end = close;
            if named_boundary.is_none() {
                boundary = SurfaceBodyBoundary::CompoundClose;
            }
        } else if let Some(close) = row_spline_close {
            body_end = close;
            boundary = SurfaceBodyBoundary::CompoundClose;
        } else if let Some(layout) = inline {
            if let Some(close) = layout.terminal_close {
                body_end = add_off(*body_start, close)?;
                boundary = SurfaceBodyBoundary::CompoundClose;
            } else if layout.ruled.is_some() {
                if let Some(relative) =
                    named_record_boundary(row.kind, &payload[*body_start..body_end], cache)
                {
                    body_end = add_off(*body_start, relative)?;
                    boundary = SurfaceBodyBoundary::NamedRecord;
                }
            }
        } else if let Some(length) = named_envelope.or_else(|| {
            (row.kind == SurfaceKind::Cylinder)
                .then(|| {
                    cylinder_frame_readers::complete_rows::envelope_len_before_prototype(
                        payload.get(*body_start..next_row)?,
                    )
                })
                .flatten()
        }) {
            body_end = add_off(*body_start, length)?;
            boundary = SurfaceBodyBoundary::NamedRecord;
        } else {
            if let Some(relative) = surface_row_compound_close(
                ctx,
                row,
                &payload[*body_start..body_end],
                cache,
                losses,
            )? {
                let close = add_off(*body_start, relative)?;
                envelope_close = Some(close);
                body_end = close;
                boundary = SurfaceBodyBoundary::CompoundClose;
            }
            if let Some(relative) =
                named_record_boundary(row.kind, &payload[*body_start..body_end], cache)
            {
                body_end = add_off(*body_start, relative)?;
                boundary = SurfaceBodyBoundary::NamedRecord;
            }
        }
        if let Some((contour_records, unresolved_contours)) = &mut contours {
            let frame_end = frame_containing(&frames, row.offset, |span| span)
                .map_or(payload.len(), |frame| frame.end);
            let contour_row_end = row_index
                .checked_add(1_usize)
                .and_then(|next| rows.get(next))
                .filter(|next| next.offset < frame_end)
                .map_or(frame_end, |next| next.offset);
            if *body_start < contour_row_end {
                let first_pass_span = fillet_body_end.is_none() && next_row == contour_row_end;
                let spline_close = if first_pass_span {
                    row_spline_close
                } else {
                    positional_spline_close(
                        payload,
                        rows,
                        row,
                        *body_start..contour_row_end,
                        prototypes,
                        &mut spline_replays,
                        cache,
                    )?
                };
                let (row_inline, row_envelope_close) =
                    if first_pass_span && named_envelope.is_none() {
                        (inline, envelope_close)
                    } else {
                        let body = &payload[*body_start..contour_row_end];
                        let row_inline = if spline_close.is_none() {
                            inline_surface_body(ctx, row, body, cache, losses)?
                        } else {
                            None
                        };
                        let row_envelope_close = if spline_close.is_none() && row_inline.is_none() {
                            surface_row_compound_close(ctx, row, body, cache, losses)?
                                .map(|relative| add_off(*body_start, relative))
                                .transpose()?
                        } else {
                            None
                        };
                        (row_inline, row_envelope_close)
                    };
                let contour_start = if let Some(close) = spline_close {
                    close.checked_add(1)
                } else if let Some(layout) = row_inline {
                    layout
                        .terminal_close
                        .and_then(|close| body_start.checked_add(close)?.checked_add(1))
                } else if let Some(local_start) = row_envelope_close.and_then(|c| c.checked_add(1))
                {
                    let complete_plane = (row.kind == SurfaceKind::Plane)
                        .then(|| plane_rows::read_row(payload, row, *body_start, contour_row_end))
                        .flatten()
                        .filter(|plane| plane.compound_closed);
                    if complete_plane
                        .as_ref()
                        .is_some_and(|plane| plane.null_contour)
                    {
                        None
                    } else {
                        complete_plane
                            .and_then(|plane| body_start.checked_add(plane.frame_close))
                            .or_else(|| first_compound_close(payload, local_start, contour_row_end))
                            .and_then(|close| close.checked_add(1))
                    }
                } else {
                    None
                };
                if let Some(contour_start) = contour_start.filter(|&start| start < contour_row_end)
                {
                    match parse_surface_contour_chain(
                        payload,
                        contour_start,
                        contour_row_end,
                        row,
                        cache,
                    )? {
                        ContourChainParse::Complete(chain) => contour_records.extend(chain),
                        ContourChainParse::Absent => {}
                        ContourChainParse::Damaged {
                            kept,
                            stopped_at,
                            reason,
                        } => {
                            let kept_count = kept.len();
                            contour_records.extend(kept);
                            unresolved_contours.record(row, stopped_at, kept_count, reason)?;
                        }
                    }
                }
            }
        }
        let body = payload[*body_start..body_end].to_vec();
        let scalar_tokens = scalar_tokens(row.kind, &body, cache);
        let opaque_spans = opaque_spans(&body, &scalar_tokens);
        let scalar_frames = scalar_frames(&scalar_tokens);
        let mut record = SurfaceParameterRecord {
            surface_id: row.id,
            scalar_tokens: scalar_tokens.into_iter().collect(),
            opaque_spans,
            scalar_frames,
            carrier: SurfaceParameterCarrier::Unresolved(row.kind),
            type26_minor_radius: inline.map_or(InlineType26MinorRadius::Absent, |layout| {
                layout.type26_minor_radius
            }),
            body,
            boundary,
            offset: row.offset,
            body_offset: *body_start,
        };
        let inline_carrier = inline.and_then(|layout| layout.carrier);
        let ruled = inline.and_then(|layout| layout.ruled);
        let carrier = match row.kind {
            SurfaceKind::Cylinder => {
                let complete_rotation = inline.is_some_and(|layout| {
                    layout.rotation_frame
                        && matches!(layout.carrier, Some(InlineSurfaceCarrier::Cylinder { frame, .. }) if frame.parameter_bounds().is_some())
                });
                let matrix_named = (!complete_rotation)
                    .then(|| {
                        cylinder_frame_readers::named_rotation_cylinder_frame(
                            row, &record, rows, prototypes, &bounds, cache,
                        )
                    })
                    .flatten();
                let revolution_named = (!complete_rotation
                    && !matrix_named.is_some_and(
                        cylinder_frame_readers::CylinderRotationFrame::is_complete_row,
                    ))
                .then(|| revolution::named_frame(row, &record, rows, prototypes, &bounds, cache))
                .flatten();
                let matrix_frame =
                    matrix_named.and_then(cylinder_frame_readers::CylinderRotationFrame::frame);
                let revolution_frame = revolution_named.and_then(revolution::Admission::frame);
                let named = matrix_named.is_some() || revolution_named.is_some();
                // Where both productions admit a frame, the complete rotation
                // wins: it reads a quarter-turn envelope in the lane of that form.
                let named_frame = revolution_frame.or(matrix_frame);
                let inline_without_carrier = inline.filter(|layout| layout.carrier.is_none());
                let revolution_refused = refused_rotation_inline
                    || (revolution_named.is_some() && named_frame.is_none())
                    || inline_without_carrier.is_some_and(|layout| layout.rotation_frame);
                let refused = revolution_refused
                    || (named && named_frame.is_none())
                    || inline_without_carrier.is_some_and(|layout| layout.matrix_frame);
                // A row has one carrier, so its first unresolved reading is its only loss.
                if inline_without_carrier.is_some_and(|layout| layout.rotation_cylinder) {
                    losses.push(crate::loss::CreoLossCode::CylinderRotationEnvelopeUnresolved.note(format!(
                        "Cylinder {} at byte {} has a complete signed frame and radius that conflict with its envelope; its compounds remain native",
                        row.id, row.offset
                    )));
                } else if revolution_refused {
                    losses.push(crate::loss::CreoLossCode::RevolutionCarrierUnresolved.note(format!("Cylinder {} at byte {} requires an agreeing complete rotation field, positive radius, and bounded envelope; its source remains native", row.id,row.offset)));
                } else if refused {
                    losses.push(crate::loss::CreoLossCode::CylinderRotationFrameUnresolved.note(format!(
                        "Cylinder {} at payload byte {} has a rotation frame that conflicts with its bounded envelope; its source remains native", row.id, row.offset,
                    )));
                }
                if refused {
                    record.carrier = SurfaceParameterCarrier::RotationCylinderRefused;
                }
                let frame = match inline_carrier {
                    _ if refused => None,
                    _ if named => named_frame,
                    Some(InlineSurfaceCarrier::Cylinder { frame, .. }) => Some(frame),
                    _ if inline
                        .is_some_and(|layout| layout.matrix_frame || layout.rotation_cylinder) =>
                    {
                        None
                    }
                    _ => {
                        match cylinder_frame_readers::decode_positional_cylinder_frame(
                            &record.body,
                            cache,
                        ) {
                            cylinder_frame_readers::PositionalCylinderRead::Resolved(frame) => {
                                Some(frame)
                            }
                            cylinder_frame_readers::PositionalCylinderRead::Ambiguous => {
                                losses.push(crate::loss::CreoLossCode::VisibGeomSurfaceAmbiguous.note(format!(
                                    "Cylinder {} at byte {} matches disagreeing positional cylinder layouts; its source remains native",
                                    row.id, row.offset
                                )));
                                None
                            }
                            cylinder_frame_readers::PositionalCylinderRead::Unresolved => {
                                record.type24_round_frame(cache)
                            }
                        }
                    }
                };
                let split_bounds = if refused {
                    None
                } else {
                    split_cylinder_outline_bounds(&record.body, &record.scalar_tokens)
                };
                match (frame, split_bounds) {
                    (Some(frame), split_bounds) => Some(InlineSurfaceCarrier::Cylinder {
                        frame,
                        split_bounds,
                    }),
                    (None, Some(bounds)) => Some(InlineSurfaceCarrier::CylinderBounds(bounds)),
                    (None, None) => None,
                }
            }
            SurfaceKind::Cone => match inline_carrier {
                Some(InlineSurfaceCarrier::Cone(frame)) => Some(InlineSurfaceCarrier::Cone(frame)),
                _ if inline.is_some() || named_envelope.is_some() => None,
                _ => decode_positional_cone_frame(&record.body, cache)
                    .map(InlineSurfaceCarrier::Cone),
            },
            SurfaceKind::TorusOrSphere => match inline_carrier {
                Some(InlineSurfaceCarrier::Torus(frame)) => {
                    Some(InlineSurfaceCarrier::Torus(frame))
                }
                _ if named_envelope.is_some() => None,
                _ => decode_positional_torus_frame(&record.body, cache)
                    .map(InlineSurfaceCarrier::Torus),
            },
            SurfaceKind::Extrusion(_) if ruled.is_some() => None,
            SurfaceKind::Extrusion(variant) => decode_tabulated_cylinder_frame(&record.body, cache)
                .map(|(frame, _)| InlineSurfaceCarrier::Tabulated { variant, frame }),
            SurfaceKind::Plane
            | SurfaceKind::Spline
            | SurfaceKind::Fillet
            | SurfaceKind::Revolution => None,
        };
        if let Some(suffix_start) = inline.and_then(|layout| layout.withheld_cone_origin_start) {
            record.carrier = SurfaceParameterCarrier::WithheldConeOrigin { suffix_start };
        } else if let Some(carrier) = carrier {
            record.carrier = SurfaceParameterCarrier::Resolved(carrier);
        } else if let Some(frame) = ruled {
            record.carrier = SurfaceParameterCarrier::ResolvedRuled(Box::new(frame));
        } else if let Some(fillet_carrier) = fillet_carrier {
            record.carrier = SurfaceParameterCarrier::ResolvedFillet(Box::new(fillet_carrier));
        }
        records.push(record);
    }
    if let Some((contour_records, _)) = contours {
        contour_records
            .as_mut_slice()
            .sort_by_key(|left| left.offset);
    }
    Ok(records)
}

enum ContourChainParse {
    Absent,
    Complete(Vec<SurfaceContourRecord>),
    Damaged {
        kept: Vec<SurfaceContourRecord>,
        stopped_at: usize,
        reason: &'static str,
    },
}

fn is_absent_id_tail(payload: &[u8], cursor: usize, end: usize) -> bool {
    let Some((id, after_id)) = compact_int(payload, cursor) else {
        return false;
    };
    id != 0
        && Some(after_id) == cursor.checked_add(2_usize)
        && matches!(
            payload.get(after_id..end),
            Some([0xe1, 0xe3] | [0xe1, 0xf4, _])
        )
}

fn parse_surface_contour_chain(
    payload: &[u8],
    start: usize,
    end: usize,
    row: &SurfaceRow,
    cache: &scalar::ScalarCache,
) -> Result<ContourChainParse, CodecError> {
    let mut cursor = start;
    let mut chain = Vec::new();
    // Include 3-byte packed compact-int leads (0xc0..=0xdf) alongside 2-byte
    // canonical leads (0x80..=0xbf) so unread packed contour headers report
    // SurfaceContourChainUnresolved rather than appearing absent.
    let has_header_lead = |offset: usize| matches!(payload.get(offset), Some(0x80..=0xdf));
    let damaged = |kept: Vec<SurfaceContourRecord>, stopped_at: usize, reason: &'static str| {
        ContourChainParse::Damaged {
            kept,
            stopped_at,
            reason,
        }
    };
    loop {
        let contour_start = cursor;
        if cursor >= end {
            return Ok(if chain.is_empty() {
                ContourChainParse::Absent
            } else {
                damaged(chain, cursor, "missing terminal contour marker")
            });
        }
        if cursor.checked_add(2).is_none_or(|next| next > end) {
            return Ok(if chain.is_empty() && !has_header_lead(cursor) {
                ContourChainParse::Absent
            } else {
                damaged(chain, cursor, "truncated curve header reference")
            });
        }
        let Some((curve_header_id, after_head)) = compact_int(payload, cursor)
            .filter(|&(id, after)| Some(after) == cursor.checked_add(2_usize) && id != 0)
        else {
            return Ok(if chain.is_empty() && !has_header_lead(cursor) {
                ContourChainParse::Absent
            } else {
                damaged(chain, cursor, "invalid curve header reference")
            });
        };
        let Some(&trv) = payload.get(after_head) else {
            return Ok(damaged(chain, after_head, "missing contour role byte"));
        };
        if !matches!(trv, 0x00..=0x03 | 0xf6) {
            return Ok(
                if chain.is_empty() && is_absent_id_tail(payload, cursor, end) {
                    ContourChainParse::Absent
                } else {
                    damaged(chain, after_head, "invalid contour role byte")
                },
            );
        }
        let Some(envelope_offset) = after_head.checked_add(1_usize) else {
            return Ok(damaged(
                chain,
                after_head,
                "contour envelope offset overflow",
            ));
        };
        let mut parameter_envelope = [None; 4];
        cursor = envelope_offset;
        for value in &mut parameter_envelope {
            let Some((decoded, next)) =
                decode_surface_contour_envelope_scalar(payload, cursor, cache)
            else {
                return Ok(damaged(
                    chain,
                    cursor,
                    "truncated or invalid parameter envelope scalar",
                ));
            };
            if next > end || decoded.is_some_and(|value| !value.is_finite()) {
                return Ok(damaged(
                    chain,
                    cursor,
                    "parameter envelope scalar out of bounds or non-finite",
                ));
            }
            *value = decoded;
            cursor = next;
        }
        let Some(&close) = payload.get(cursor) else {
            return Ok(damaged(chain, cursor, "missing contour close marker"));
        };
        if !matches!(close, psb::token::COMPOUND_CLOSE | 0xe1) {
            return Ok(damaged(chain, cursor, "invalid contour close marker"));
        }
        let Some(next) = cursor.checked_add(1_usize) else {
            return Ok(damaged(chain, cursor, "contour close offset overflow"));
        };
        cursor = next;
        let contour_end = cursor;
        let terminal = close == 0xe1;
        let separator_reference =
            if !terminal && payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Some(ref_start) = cursor.checked_add(1_usize) else {
                    return Ok(damaged(
                        chain,
                        cursor,
                        "separator reference offset overflow",
                    ));
                };
                let Ok((reference, next)) = psb::reference_id(payload, ref_start) else {
                    return Ok(damaged(chain, cursor, "invalid separator reference"));
                };
                if next > end {
                    return Ok(damaged(chain, cursor, "separator reference past row end"));
                }
                cursor = next;
                Some(reference)
            } else {
                None
            };
        let body = payload[contour_start..contour_end].to_vec();
        chain.push(SurfaceContourRecord {
            surface_id: row.id,
            chain_index: chain.len(),
            curve_header_id,
            trv,
            parameter_envelope,
            separator_reference,
            body,
            offset: contour_start,
            envelope_offset,
            surface_row_offset: row.offset,
        });
        if terminal {
            return Ok(ContourChainParse::Complete(chain));
        }
        if cursor >= end {
            return Ok(damaged(chain, cursor, "missing terminal contour marker"));
        }
    }
}

fn decode_surface_contour_envelope_scalar(
    payload: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(Option<f64>, usize)> {
    if payload.get(offset) == Some(&0x34) {
        let end = offset.checked_add(3_usize)?;
        payload.get(offset..end).map(|_| (None, end))
    } else {
        scalar::decode_in_surface_row_lane(payload, offset, cache)
            .map(|(value, next)| (Some(value), next))
    }
}

/// The frames that `decode` reads after each compound close of `body`, each
/// with the offset after it.
fn frames_after_closes<'a, Frame>(
    body: &'a [u8],
    decode: impl Fn(usize) -> Option<(Frame, usize)> + 'a,
) -> impl Iterator<Item = (Frame, usize)> + 'a {
    body.iter()
        .enumerate()
        .filter(|(_, byte)| **byte == psb::token::COMPOUND_CLOSE)
        .filter_map(move |(close, _)| decode(close.checked_add(1_usize)?))
}

/// The frame of the first compound close at which every frame that ends there
/// agrees, with the offset of that close.
fn first_closed_frame<Frame: Copy + PartialEq>(
    body: &[u8],
    frames: impl Iterator<Item = (Frame, usize)>,
) -> Option<(Frame, usize)> {
    let mut closed = frames
        .filter(|(_, end)| body.get(*end) == Some(&psb::token::COMPOUND_CLOSE))
        .collect::<Vec<_>>();
    closed.sort_by_key(|(_, end)| *end);
    closed
        .chunk_by(|left, right| left.1 == right.1)
        .find_map(|frames| all_equal(frames.iter().copied()))
}

fn first_closed_torus_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalTorusFrame, usize)> {
    first_closed_frame(body, positional_torus_frames(body, cache))
}

pub(super) fn unique_complete_frame<Frame: Copy + PartialEq>(
    body: &[u8],
    frames: impl Iterator<Item = (Frame, usize)>,
) -> Option<Frame> {
    all_equal(frames.filter_map(|(frame, end)| (end == body.len()).then_some(frame)))
}

fn decode_positional_torus_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalTorusFrame> {
    unique_complete_frame(body, positional_torus_frames(body, cache))
}

fn positional_torus_frames<'a>(
    body: &'a [u8],
    cache: &'a scalar::ScalarCache,
) -> impl Iterator<Item = (PositionalTorusFrame, usize)> + 'a {
    frames_after_closes(body, |start| {
        decode_positional_torus_after_envelope(body, start, cache)
    })
}

pub(super) type OrthonormalLocalFrame = ([f64; 3], [f64; 3], [f64; 3]);

pub(super) fn orthonormal_local_system_frame(slots: [f64; 12]) -> Option<OrthonormalLocalFrame> {
    let [x, y, z, origin] = local_system_columns(slots);
    let columns = [x, y, z];
    let length = Vector3::from(columns[0]).norm();
    (length.is_finite() && length > EPS_SURFACE_NONZERO).then_some(())?;
    let columns = columns.map(|column| column.map(|value| value / length));
    let frame = Transform::from_columns(columns.map(Vector3::from))?;
    (frame.rigid_mirrored(scalar::EPS_SUPPORT_FRAME_AGREEMENT) == Some(false)).then_some(())?;
    let [ref_direction, _, axis] = columns;
    Some((origin, axis, ref_direction))
}

pub(super) fn decode_orthonormal_frame_with_radii<const N: usize>(
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
    allow_cylinder_rotation: bool,
) -> Option<(OrthonormalLocalFrame, [f64; N], usize)> {
    let local = body.get(local_start..)?;
    let (slots, frame_end) = scalar::decode_positional_torus_local_system_prefix(local, cache)
        .or_else(|| {
            allow_cylinder_rotation
                .then(|| scalar::decode_cylinder_rotation_prefix(local, cache))
                .flatten()
        })?;
    let mut cursor = local_start.checked_add(frame_end)?;
    let mut radii = [0.0; N];
    for radius in &mut radii {
        let (value, next) = scalar::decode_type26_radius_slot(body, cursor, cache)?;
        *radius = value;
        cursor = next;
    }
    let frame = orthonormal_local_system_frame(slots.get())?;
    Some((frame, radii, cursor))
}

fn decode_positional_torus_after_envelope(
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
) -> Option<(PositionalTorusFrame, usize)> {
    let ((origin, stored_axis, ref_direction), [major_radius, minor_radius], end) =
        decode_orthonormal_frame_with_radii::<2>(body, local_start, cache, true)?;
    (major_radius.is_finite()
        && major_radius >= 0.0
        && minor_radius.is_finite()
        && minor_radius > 0.0)
        .then_some(())?;
    let frame = PositionalTorusFrame::new(
        origin,
        stored_axis,
        ref_direction,
        major_radius,
        minor_radius,
    )?;
    Some((frame, end))
}

/// The end of a cone body whose compact image is followed by an origin that
/// has no resolved lanes.
fn unresolved_compact_cone_origin(
    local: &[u8],
    frame: scalar::InlineLocalSystemFrame,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    let origin = local.get(frame.cursor..)?;
    if !matches!(origin, [0x18, 0x19 | 0x32, ..]) {
        return None;
    }
    let (value, end) = scalar::decode_in_surface_row_lane(origin, 9_usize, cache)?;
    (value.is_finite() && end == 12_usize).then_some(())?;
    let cursor = frame.cursor.checked_add(end)?;
    let (suffix, end) = decode_inline_surface_suffix_at(SurfaceKind::Cone, local, cursor, cache)?;
    ApexConeHalfAngle::new(suffix[0])?;
    Some(end)
}

/// The bytes of a half-angle token as [`decode_cone_half_angle_scalar`] reads it:
/// the prefix, and six bytes after the two that the prefix stands for.
const CONE_HALF_ANGLE_BYTES: usize = 7;

fn decode_cone_half_angle_scalar(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let (value, end) = scalar::decode_positive_dict(data, offset).or_else(|| {
        let head = *data.get(offset)?;
        scalar::dict_head(head).and_then(|dict| scalar::ieee7_dict(data, offset, dict))
    })?;
    (value.is_finite() && ApexConeHalfAngle::new(value.abs()).is_some()).then_some((value, end))
}

fn cone_frame_from_local_slots(
    slots: [f64; 12],
    signed_half_angle: f64,
) -> Option<PositionalConeFrame> {
    let half_angle = ApexConeHalfAngle::new(signed_half_angle.abs())?;
    let [reference, transverse, axis] = [
        [slots[0], slots[3], slots[6]],
        [slots[1], slots[4], slots[7]],
        [slots[2], slots[5], slots[8]],
    ]
    .map(crate::vecmath::normalize);
    let (reference, transverse, axis) = (reference?, transverse?, axis?);
    let frame = Transform::from_columns([reference, transverse, axis].map(Vector3::from))?;
    let [.., origin] = local_system_lanes(slots);
    (frame.rigid_mirrored(EPS_SURFACE_AGREEMENT) == Some(false)).then_some(())?;
    let reference = if signed_half_angle < 0.0 {
        reference.map(|value| -value)
    } else {
        reference
    };
    PositionalConeFrame::new(origin, axis, reference, half_angle)
}

/// More bytes than the twelve slots of a local system take. No separator stands
/// between two tokens, each token fills at least one slot, and no token of these
/// lanes is longer than eight bytes. The slots thus take at most 97 bytes with
/// the `e1` after them, and 109 bytes if every token had nine.
const LOCAL_SYSTEM_SPAN: usize = 12 * 16;

/// The offsets at which the slots of a local system that ends at `end` can start,
/// in rising order.
fn local_system_starts(end: usize) -> impl Iterator<Item = usize> {
    (0..end).rev().take(LOCAL_SYSTEM_SPAN).rev()
}

fn compact_cone_local_slots(body: &[u8], cache: &scalar::ScalarCache) -> Option<[f64; 12]> {
    if let Some(slots) = scalar::axis_unit_matrix_slots(body, cache) {
        return Some(slots.get());
    }
    if let Some((slots, end)) = scalar::decode_positional_torus_local_system_prefix(body, cache) {
        if end == body.len() {
            return Some(slots.get());
        }
    }
    let mut refusal = ScalarBodyRefusal::default();
    let slots = sequential_named_local_system_slots(body, 12, cache, &mut refusal)?;
    slots
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn decode_compact_matrix_cone_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalConeFrame> {
    let start = body.len().checked_sub(CONE_HALF_ANGLE_BYTES)?;
    let (signed_half_angle, _) = decode_cone_half_angle_scalar(body, start)?;
    if signed_half_angle >= 0.0 {
        return None;
    }
    let mut frames = Vec::new();
    for slot_start in local_system_starts(start) {
        let Some(slots) = compact_cone_local_slots(&body[slot_start..start], cache) else {
            continue;
        };
        if let Some(frame) = cone_frame_from_local_slots(slots, signed_half_angle) {
            if !frames.contains(&frame) {
                frames.push(frame);
            }
        }
    }
    let mut frames = frames.into_iter();
    let frame = frames.next()?;
    frames.next().is_none().then_some(frame)
}

fn compact_cone_body_end(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    let mut candidate_ends = Vec::new();
    for start in 0..body.len() {
        let Some((signed_half_angle, angle_end)) = decode_cone_half_angle_scalar(body, start)
        else {
            continue;
        };
        if signed_half_angle >= 0.0
            || body.get(angle_end) != Some(&psb::token::COMPOUND_CLOSE)
            || candidate_ends.contains(&angle_end)
        {
            continue;
        }
        candidate_ends.push(angle_end);
    }
    candidate_ends.sort_unstable();
    candidate_ends
        .into_iter()
        .find(|&end| decode_compact_matrix_cone_frame(&body[..end], cache).is_some())
}

fn decode_positional_cone_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalConeFrame> {
    decode_planar_envelope_cone_frame(body, cache)
        .or_else(|| decode_compact_matrix_cone_frame(body, cache))
}

fn decode_planar_envelope_cone_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalConeFrame> {
    let close = |left: f64, right: f64| {
        let scale = left.abs().max(right.abs()).max(1.0);
        (left - right).abs() <= EPS_SURFACE_AGREEMENT * scale
    };
    let mut cursor = 1;
    let (outer_distance, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let first_separator = match body.first()? {
        0x15 => 0x18,
        0x17 => 0x15,
        _ => return None,
    };
    (body.get(cursor) == Some(&first_separator)).then_some(())?;
    cursor = cursor.checked_add(1_usize)?;
    let (inner_distance, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
    cursor = next;
    let (radial_low, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    let (inner_axial, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    if body[0] == 0x15 {
        (body.get(cursor) == Some(&0x18)).then_some(())?;
        cursor = cursor.checked_add(1_usize)?;
    } else {
        let (repeated_radial_low, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        close(repeated_radial_low, radial_low).then_some(())?;
        cursor = next;
    }
    let (radial_high, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    let (outer_axial, next) =
        scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
    cursor = next;
    if body[0] == 0x15 {
        let (repeated_radial_high, next) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, cursor, cache)?;
        close(repeated_radial_high, radial_high).then_some(())?;
        cursor = next;
        (cursor == body.len()).then_some(())?;
    } else {
        let (_, next) = scalar::decode_model_reference_coordinate(body, cursor, cache)?;
        (body.get(next..) == Some(&[0xf7, 0x2c])).then_some(())?;
    }

    [
        outer_distance,
        inner_distance,
        radial_low,
        radial_high,
        inner_axial,
        outer_axial,
    ]
    .into_iter()
    .all(f64::is_finite)
    .then_some(())?;
    (outer_distance > 0.0 && inner_distance > 0.0 && radial_high > 0.0).then_some(())?;
    close(radial_low, -radial_high).then_some(())?;
    let outer_apex = outer_axial - outer_distance;
    let inner_apex = inner_axial - inner_distance;
    close(outer_apex, inner_apex).then_some(())?;
    let half_angle = ApexConeHalfAngle::new(radial_high.atan2(outer_distance))?;
    PositionalConeFrame::new(
        [0.0, outer_apex.midpoint(inner_apex), 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        half_angle,
    )
}

pub(crate) fn prototype_cone_frame(record: &SurfacePrototypeRecord) -> Option<PositionalConeFrame> {
    (record.family == SurfacePrototypeFamily::Cone).then_some(())?;
    let local_system = record.field("local_sys")?;
    local_system
        .body
        .starts_with(&psb::token::LOCAL_SYSTEM_PREFIX)
        .then_some(())?;
    let SurfaceNamedValue::ScalarSequence(angles) = &record.field("half_angle")?.value else {
        return None;
    };
    let [half_angle] = angles.as_slice() else {
        return None;
    };
    let signed_half_angle = *half_angle;
    let slots = local_system.value.local_system_slots()?;
    cone_frame_from_local_slots(slots, signed_half_angle)
}

pub(crate) fn decode_tabulated_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(TabulatedCylinderFrame, usize)> {
    const FRAME_MARKER: &[u8] = &[0x00, 0x0c, 0x9a];
    let marker = find(body, FRAME_MARKER, 0)?;
    let mut cursor = marker.checked_add(FRAME_MARKER.len())?;
    let mut values = [0.0; 6];
    let mut prefixes = [0; 6];
    for slot in 0..6 {
        prefixes[slot] = *body.get(cursor)?;
        let (value, next) = if matches!(slot, 1 | 4) && body.get(cursor) == Some(&0x18) {
            (0.0, cursor.checked_add(1_usize)?)
        } else if matches!(slot, 0 | 3)
            || (matches!(slot, 1 | 4) && body.get(cursor) == Some(&0x2d))
        {
            scalar::decode_tabulated_cylinder_first_frame_coordinate(body, cursor, cache)?
        } else {
            scalar::decode_tabulated_cylinder_frame_coordinate(body, cursor, cache)?
        };
        values[slot] = value;
        cursor = next;
    }
    Some((TabulatedCylinderFrame::new(values, prefixes)?, cursor))
}

/// Decode a seven-byte `4d`, `50`, or `54` second directrix coordinate that
/// omits IEEE byte one. Exactly one owner-frame `41 <byte 1> <tail>` scalar
/// with the same six-byte tail supplies the value.
fn paired_short_second_coordinate(
    body: &[u8],
    offset: usize,
    frame: &TabulatedCylinderFrame,
) -> Option<(f64, usize)> {
    const PAIRED_SHORT_OPENERS: [u8; 3] = [0x4d, 0x50, 0x54];
    const FULL_PARTNER_OPENER: u8 = 0x41;
    const FULL_PARTNER_IEEE_BYTE_0: u8 = 0x3f;
    PAIRED_SHORT_OPENERS
        .contains(body.get(offset)?)
        .then_some(())?;
    let tail_start = offset.checked_add(1_usize)?;
    let tail_end = offset.checked_add(7_usize)?;
    let tail = body.get(tail_start..tail_end)?;
    let mut partners = frame
        .prefixes()
        .into_iter()
        .zip(frame.values().get())
        .filter(|&(prefix, value)| {
            let bytes = value.to_be_bytes();
            prefix == FULL_PARTNER_OPENER
                && bytes[0] == FULL_PARTNER_IEEE_BYTE_0
                && bytes[2..] == *tail
        });
    let (_, value) = partners.next()?;
    partners.next().is_none().then_some((value, tail_end))
}

pub(crate) fn tabulated_cylinder_curve_replays(
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<TabulatedCylinderCurveReplay> {
    let cache = scalar::ScalarCache::from_section(payload);
    let surface_rows = rows(payload);
    let mut signatures = Vec::new();
    let mut search = 0;
    while let Some(offset) = find(payload, TABULATED_REPLAY_SIGNATURE, search) {
        signatures.push(offset);
        let Some(next) = offset.checked_add(TABULATED_REPLAY_SIGNATURE.len()) else {
            break;
        };
        search = next;
    }
    let mut replays = Vec::new();
    for (index, signature) in signatures.iter().copied().enumerate() {
        let lower = index.checked_sub(1).map_or(0, |prev| signatures[prev]);
        let limit = index
            .checked_add(1_usize)
            .and_then(|next| signatures.get(next))
            .copied()
            .unwrap_or(payload.len());
        match parse_tabulated_cylinder_replay(
            payload,
            signature,
            lower,
            limit,
            &surface_rows,
            &cache,
        ) {
            Ok(replay) => replays.push(replay),
            Err(reason) => losses.push(
                crate::loss::CreoLossCode::TabulatedCylinderReplayUnresolved.note(format!(
                    "Tabulated cylinder curve replay at payload byte {signature}: {reason}"
                )),
            ),
        }
    }
    replays.as_mut_slice().sort_by_key(|left| left.offset);
    replays
}

const TABULATED_REPLAY_SIGNATURE: &[u8] = &[
    0x13, 0xe2, 0x01, 0x00, 0x03, 0x18, 0xe6, 0x0f, 0xe6, 0xf8, 0x04, 0xf7,
];

fn parse_tabulated_cylinder_replay(
    payload: &[u8],
    signature: usize,
    owner_lower_bound: usize,
    limit: usize,
    surface_rows: &[SurfaceRow],
    cache: &scalar::ScalarCache,
) -> Result<TabulatedCylinderCurveReplay, &'static str> {
    let (curve_id, replay_offset) =
        id_ending_at(payload, signature).ok_or("missing curve identifier")?;
    let after_sig = signature
        .checked_add(TABULATED_REPLAY_SIGNATURE.len())
        .ok_or("signature offset overflow")?;
    let (control_point_start, after_cp) =
        psb::reference_id(payload, after_sig).map_err(|_| "invalid control-point reference")?;
    let after_cp_end = after_cp
        .checked_add(3_usize)
        .ok_or("control-point header overflow")?;
    if payload.get(after_cp..after_cp_end) != Some(&[0xfb, 0xe2, 0xf7]) {
        return Err("missing control-point header separator");
    }
    let (successor_reference, control_body_start) =
        psb::reference_id(payload, after_cp_end).map_err(|_| "invalid successor reference")?;
    let separator_limit = limit
        .checked_sub(3)
        .ok_or("truncated before first separator")?;
    let mut first_separators = (control_body_start..separator_limit).filter_map(|offset| {
        let sep_end = offset.checked_add(3_usize)?;
        (payload.get(offset..sep_end) == Some(&[0x18, 0xf1, 0xf7]))
            .then(|| {
                let (reference, after) = psb::reference_id(payload, sep_end).ok()?;
                (reference == control_point_start && payload.get(after) == Some(&0xe2))
                    .then_some((offset, after.checked_add(1_usize)?))
            })
            .flatten()
    });
    let (first_separator, first_body_start) =
        first_separators.next().ok_or("missing first separator")?;
    if first_separators.next().is_some() {
        return Err("ambiguous first separator");
    }
    let terminal_limit = limit
        .checked_sub(4)
        .ok_or("truncated before terminal marker")?;
    let mut terminals = (first_body_start..terminal_limit).filter_map(|offset| {
        let sep_end = offset.checked_add(3_usize)?;
        (payload.get(offset..sep_end) == Some(&[0x18, 0xf2, 0xf7]))
            .then(|| {
                let (reference, after) = psb::reference_id(payload, sep_end).ok()?;
                let end = after.checked_add(2_usize)?;
                (payload.get(after..end) == Some(&[0xf6, 0xe3])).then_some((offset, end, reference))
            })
            .flatten()
    });
    let (terminal, terminal_end, terminal_reference) =
        terminals.next().ok_or("missing terminal marker")?;
    if terminals.next().is_some() {
        return Err("ambiguous terminal marker");
    }
    let mut middle_separators = (first_body_start..terminal).filter(|offset| {
        offset
            .checked_add(2_usize)
            .and_then(|end| payload.get(*offset..end))
            == Some(&[0x18, 0xe2])
    });
    let (Some(second_separator), Some(third_separator), None) = (
        middle_separators.next(),
        middle_separators.next(),
        middle_separators.next(),
    ) else {
        return Err("expected two middle separators");
    };
    let second_body_start = second_separator
        .checked_add(2_usize)
        .ok_or("second separator overflow")?;
    let third_body_start = third_separator
        .checked_add(2_usize)
        .ok_or("third separator overflow")?;
    let bodies = [
        &payload[control_body_start..first_separator],
        &payload[first_body_start..second_separator],
        &payload[second_body_start..third_separator],
        &payload[third_body_start..terminal],
    ];
    if bodies.iter().any(|body| body.is_empty()) {
        return Err("empty control-point body");
    }
    let owner = surface_rows
        .iter()
        .rev()
        .find(|row| row.offset > owner_lower_bound && row.offset < replay_offset)
        .ok_or("missing owning surface row")?;
    if owner.kind != SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder) {
        return Err("owning surface row is not a tabulated cylinder");
    }
    let owner_frame = decode_tabulated_cylinder_frame(&payload[owner.offset..replay_offset], cache)
        .map(|(frame, _)| frame);
    let decode_point = |body: &[u8]| {
        let (first, after_first) =
            scalar::decode_tabulated_cylinder_first_coordinate(body, 0, cache)?;
        let (second, end) = owner_frame
            .as_ref()
            .and_then(|frame| paired_short_second_coordinate(body, after_first, frame))
            .or_else(|| {
                scalar::decode_tabulated_cylinder_second_coordinate(body, after_first, cache)
            })?;
        (end == body.len() && first.is_finite() && second.is_finite()).then_some([first, second])
    };
    let control_points = std::array::from_fn(|index| decode_point(bodies[index]));
    let control_point_1 = control_point_start
        .checked_add(1_u32)
        .ok_or("control-point id overflow")?;
    let control_point_2 = control_point_start
        .checked_add(2_u32)
        .ok_or("control-point id overflow")?;
    let last_control_point = control_point_start
        .checked_add(3_u32)
        .ok_or("control-point id overflow")?;
    Ok(TabulatedCylinderCurveReplay {
        body: payload[replay_offset..terminal_end].to_vec(),
        surface_id: owner.id,
        curve_id,
        curve_type: 0x13,
        flip: 0x01,
        tangent_condition: 0x00,
        degree: 3,
        parameter_body: [0x18, 0xe6, 0x0f, 0xe6].to_vec(),
        control_point_ids: [
            control_point_start,
            control_point_1,
            control_point_2,
            last_control_point,
        ],
        successor_reference,
        control_point_bodies: bodies.map(|body| body.to_vec().into()),
        control_points,
        terminal_reference,
        offset: replay_offset,
        surface_row_offset: owner.offset,
    })
}

/// The close of one positional row body. A complete plane row states where its
/// envelope ends; every other body is searched for its close.
fn surface_row_compound_close(
    ctx: &DecodeContext<'_>,
    row: &SurfaceRow,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<usize>, CodecError> {
    let complete = (row.kind == SurfaceKind::Plane)
        .then(|| plane_rows::read_row(body, row, 0, body.len()))
        .flatten()
        .filter(|plane| plane.compound_closed);
    if let Some(plane) = complete {
        return Ok(Some(plane.envelope_body.len()));
    }
    surface_body_compound_close(ctx, row.kind, body, cache, losses)
}

fn surface_body_compound_close(
    ctx: &DecodeContext<'_>,
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<usize>, CodecError> {
    if kind == SurfaceKind::Plane {
        if let Some(close) = plane_envelope_compound_close(ctx, body, cache, losses)? {
            return Ok(Some(close));
        }
    }
    Ok(scalar_surface_body_compound_close(kind, body, cache))
}

fn scalar_surface_body_compound_close(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    if kind == SurfaceKind::Cone {
        if let Some(end) = compact_cone_body_end(body, cache) {
            return Some(end);
        }
        if let Some(layout) = cone_half_angle_before_close(body) {
            return Some(layout.end);
        }
    }
    if matches!(kind, SurfaceKind::Extrusion(_)) {
        if let Some((_, cursor)) = decode_tabulated_cylinder_frame(body, cache) {
            if let Some(close) =
                psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE)
            {
                return Some(close);
            }
        }
    }
    let closed = match kind {
        SurfaceKind::TorusOrSphere => first_closed_torus_frame(body, cache).map(|(_, close)| close),
        SurfaceKind::Cylinder => {
            cylinder_frame_readers::first_closed_orthonormal_cylinder_frame(body, cache)
                .map(|(_, close)| close)
        }
        _ => None,
    };
    if closed.is_some() {
        return closed;
    }
    let mut cursor = prefixed_round_scalars(kind, body, cache).map_or(0, |(_, end)| end);
    while cursor < body.len() {
        if body[cursor] == psb::token::COMPOUND_CLOSE {
            return Some(cursor);
        }
        if body[cursor] == psb::token::ENTITY_REF {
            if let Some(Ok((_, next))) = cursor
                .checked_add(1_usize)
                .map(|ref_start| psb::reference_id(body, ref_start))
            {
                cursor = next;
                continue;
            }
        }
        if let Some((_, next)) = decode_row_scalar(kind, body, cursor, cache) {
            cursor = next;
        } else {
            let Some(step) = cursor.checked_add(1_usize) else {
                break;
            };
            cursor = step;
        }
    }
    None
}

fn first_compound_close(payload: &[u8], start: usize, end: usize) -> Option<usize> {
    const OUTLINE_PAIR_SEPARATOR_CLOSE: &[u8] = &[0x00, 0x0c, 0x98, psb::token::COMPOUND_CLOSE];

    let separator_close =
        cadmpeg_core::bytes::find_in(payload, OUTLINE_PAIR_SEPARATOR_CLOSE, start, end)
            .and_then(|offset| offset.checked_add(OUTLINE_PAIR_SEPARATOR_CLOSE.len()))
            .and_then(|close_end| close_end.checked_sub(1_usize));
    for token in psb::tokens(payload.get(start..end)?) {
        match token.kind {
            psb::TokenKind::CompoundClose => {
                let Some(close) = start.checked_add(token.offset) else {
                    return separator_close;
                };
                return Some(
                    separator_close.map_or(close, |separator_close| separator_close.min(close)),
                );
            }
            psb::TokenKind::NamedRecord => return separator_close,
            _ => {}
        }
    }
    separator_close
}

/// The close of the first complete frame after `start`, or the structural
/// close where no close bounds a complete frame, with the reading of the bytes
/// before it.
fn plane_local_system_compound_close(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<(usize, PlaneLocalSystemReading)>, CodecError> {
    let Some(body) = payload.get(start..end) else {
        return Ok(None);
    };
    let consumed =
        scalar::sheet_frames::plane_prefix(body, cache).map_or(0, |(_, consumed)| consumed);
    let Some(search_start) = start.checked_add(consumed) else {
        return Ok(None);
    };
    let structural_close = first_compound_close(payload, search_start, end);
    let mut structural = None;
    // A complete frame fills the bytes before its close, so it has no more than
    // the span of a local system.
    let frame_closes = (start..end).take(LOCAL_SYSTEM_SPAN);
    let closes = frame_closes.chain(
        structural_close.filter(|close| close.checked_sub(start) >= Some(LOCAL_SYSTEM_SPAN)),
    );
    for close in closes.filter(|at| payload[*at] == psb::token::COMPOUND_CLOSE) {
        let reading = plane_local_system_reading(ctx, &payload[start..close], cache, losses)?;
        if matches!(reading, PlaneLocalSystemReading::Frame(..)) {
            return Ok(Some((close, reading)));
        }
        if structural_close == Some(close) {
            structural = Some((close, reading));
        }
    }
    Ok(structural)
}

fn continues_point_tuple(name: &str, cursor: &mut psb::Cursor<'_>) -> bool {
    matches!(name, "i_pnts" | "i_points") && cursor.take_slice_if(&[psb::token::SCALAR_BODY, 0x00])
}

fn walk_named_spline_scalar_slots(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    start: usize,
    count: usize,
    cache: &scalar::ScalarCache,
    mut on_slot: impl FnMut(Option<f64>, &[u8]),
) -> (usize, usize) {
    let mut cursor = psb::Cursor::at(body, start);
    let mut filled = 0;
    let mut continued_tuple = false;
    while filled < count {
        if continues_point_tuple(name, &mut cursor) {
            continued_tuple = true;
            continue;
        }
        let slot_start = cursor.pos();
        let Some(value) =
            cursor.take_with(|data, pos| named_spline_scalar_slot(family, name, data, pos, cache))
        else {
            break;
        };
        on_slot(value, &body[slot_start..cursor.pos()]);
        let Some(next_filled) = filled.checked_add(1_usize) else {
            break;
        };
        filled = next_filled;
    }
    if continued_tuple && cursor.pos() == body.len() && filled.checked_add(1_usize) == Some(count) {
        on_slot(Some(0.0), &[]);
        filled = count;
    }
    (filled, cursor.pos())
}

fn named_spline_scalar_slots(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<ScalarTokenSlot>> {
    let mut slots = Vec::new();
    let (_, pos) =
        walk_named_spline_scalar_slots(family, name, body, 0, count, cache, |value, raw| {
            slots.push((value, raw.to_vec()));
        });
    if slots.len() != count {
        refusal.state(scalar_body_refusal(body, count, slots.len(), pos));
        return None;
    }
    if pos != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, pos));
        return None;
    }
    Some(slots)
}

/// The length of one named spline vector value at the start of `body`, with the
/// slots when the walk that found it is the walk that decodes them.
fn named_vector_scalar_body(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(usize, Option<Vec<ScalarTokenSlot>>)> {
    matches!(
        name,
        "i_pnts"
            | "i_points"
            | "end_u_tangts"
            | "end_v_tangts"
            | "end_uv_deriv"
            | "tangts"
            | "end_tangts"
    )
    .then_some(())?;
    let scalar::DimensionedScalarHeader {
        slot_count,
        values_start,
        ..
    } = scalar::dimensioned_scalar_header(body)?;
    if matches!(family, SurfacePrototypeFamily::Spline(_))
        && matches!(
            name,
            "i_points" | "end_u_tangts" | "end_v_tangts" | "end_uv_deriv"
        )
    {
        return scalar::decode_spline_frame_scalar_slots_prefix(&body[values_start..], slot_count)
            .and_then(|(_, consumed)| Some((values_start.checked_add(consumed)?, None)));
    }
    if name == "end_tangts" && slot_count == 6 {
        if let Some((_, consumed)) =
            scalar::decode_grouped_frame_scalars_prefix::<6>(&body[values_start..])
        {
            return Some((values_start.checked_add(consumed)?, None));
        }
    }
    let mut slots = Vec::new();
    let (filled, end) = walk_named_spline_scalar_slots(
        family,
        name,
        body,
        values_start,
        slot_count,
        cache,
        |value, raw| slots.push((value, raw.to_vec())),
    );
    (filled == slot_count).then_some((end, Some(slots)))
}

/// The most slots one byte of a counted `params` value body states.
///
/// Read from `docs/formats/creo_prt.md`: "In a counted `params` scalar array,
/// `e5` supplies two consecutive zero slots and `e6` supplies three. The
/// expanded slots must exactly match the declared count." Every other form
/// [`counted_parameter_scalar_slots`] admits states one slot, and every step of
/// that walk consumes at least one byte, so three slots per byte is the densest
/// parse it can answer.
// resource-cap: MAX_COUNTED_PARAMETER_SLOTS_PER_BYTE = 2
const MAX_COUNTED_PARAMETER_SLOTS_PER_BYTE: u64 = 3;

fn admitted_counted_parameter_body(body: &[u8], values_start: usize, count: u32) -> Option<&[u8]> {
    let remaining = body.get(values_start..)?;
    let value_bytes = if count == 0 {
        0_u64
    } else {
        u64::from(count)
            .checked_sub(1_u64)?
            .checked_div(MAX_COUNTED_PARAMETER_SLOTS_PER_BYTE)?
            .checked_add(1_u64)?
    };
    bounded_len(value_bytes, 1, remaining.len()).map(|_| remaining)
}

fn counted_parameter_scalar_slots(
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<Vec<ScalarTokenSlot>> {
    let state_count = body.len().checked_add(1_usize)?;
    let mut states = Vec::new();
    states.resize_with(state_count, BTreeMap::new);
    states[0].insert(0, Some(Vec::new()));
    for cursor in 0..body.len() {
        let next_cursor = cursor.checked_add(1_usize)?;
        let current = std::mem::take(&mut states[cursor]);
        for (slots_used, parse) in current {
            if slots_used >= count {
                continue;
            }
            let run: usize = match body[cursor] {
                0xe5 => 2,
                0xe6 => 3,
                _ => 0,
            };
            if run > 0 {
                if let (Some(run_tail), Some(next_slots)) =
                    (run.checked_sub(1_usize), slots_used.checked_add(run))
                {
                    if next_slots <= count {
                        let mut slots = counted_parameter_suffix(Some(0.0), &body[cursor..=cursor]);
                        slots.extend(std::iter::repeat_n((Some(0.0), Vec::new()), run_tail));
                        cadmpeg_core::decode::insert_unique_with(
                            &mut states[next_cursor],
                            next_slots,
                            || advance_counted_parameter_parse(parse, slots),
                        );
                    }
                }
                continue;
            }

            let Some(next_slot) = slots_used.checked_add(1_usize) else {
                continue;
            };
            if body[cursor] == 0x18 {
                cadmpeg_core::decode::insert_unique_with(
                    &mut states[next_cursor],
                    next_slot,
                    || {
                        advance_counted_parameter_parse(
                            parse.clone(),
                            counted_parameter_suffix(Some(0.0), &[0x18]),
                        )
                    },
                );
                if let Some((value, next)) = scalar::decode_in_lane(body, cursor, cache)
                    .filter(|(_, next)| *next > next_cursor)
                {
                    cadmpeg_core::decode::insert_unique_with(&mut states[next], next_slot, || {
                        advance_counted_parameter_parse(
                            parse,
                            counted_parameter_suffix(Some(value), &body[cursor..next]),
                        )
                    });
                }
                continue;
            }

            if let Some((value, next)) = named_spline_scalar_slot(
                &SurfacePrototypeFamily::Spline(SplineLabel::Spline),
                "params",
                body,
                cursor,
                cache,
            ) {
                cadmpeg_core::decode::insert_unique_with(&mut states[next], next_slot, || {
                    advance_counted_parameter_parse(
                        parse,
                        counted_parameter_suffix(value, &body[cursor..next]),
                    )
                });
            }
        }
    }
    states[body.len()].remove(&count).flatten()
}

fn advance_counted_parameter_parse(
    parse: Option<Vec<ScalarTokenSlot>>,
    mut suffix: Vec<ScalarTokenSlot>,
) -> Option<Vec<ScalarTokenSlot>> {
    let mut slots = parse?;
    slots.append(&mut suffix);
    Some(slots)
}

fn counted_parameter_suffix(value: Option<f64>, token: &[u8]) -> Vec<ScalarTokenSlot> {
    let token = token.to_vec();
    let slots = vec![(value, token)];
    slots
}

fn named_spline_scalar_slot(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(Option<f64>, usize)> {
    let head = *body.get(offset)?;
    let next_offset = offset.checked_add(1_usize)?;
    if head == 0x18 && next_offset == body.len() {
        return Some((Some(0.0), next_offset));
    }
    if matches!(name, "u_params" | "v_params")
        && head == 0x18
        && body
            .get(next_offset)
            .is_some_and(|next| matches!(next, 0x5b..=0xa3))
    {
        return Some((Some(0.0), next_offset));
    }
    if matches!(name, "u_params" | "v_params") && head == 0x00 {
        return scalar::decode_old_constant_override(body, offset)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(head, 0x28 | 0x41) {
        return scalar::ieee8(body, offset, 0x3f).map(|(value, next)| (Some(value), next));
    }
    if name == "params" && head == 0x2d {
        return scalar::ieee8(body, offset, 0x40).map(|(value, next)| (Some(value), next));
    }
    if matches!(
        head,
        0x0d | 0x0f
            | 0x18
            | 0x29
            | 0x2a
            | 0x2d
            | 0x2e
            | 0x2f
            | 0x42
            | 0x43
            | 0x46
            | 0x47
            | 0x48
            | 0xe4
            | 0xe6
    ) {
        return scalar::decode_in_lane(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(name, "end_v_tangts" | "end_uv_deriv" | "end_tangts") {
        return scalar::decode_tabulated_cylinder_second_coordinate(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(family, SurfacePrototypeFamily::Fillet(_))
        && name == "tangts"
        && scalar::is_tabulated_cylinder_second_coordinate_opener(head)
    {
        return scalar::decode_tabulated_cylinder_second_coordinate(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(family, SurfacePrototypeFamily::Fillet(_))
        && matches!(name, "i_pnts" | "i_points")
        && matches!(head, 0xa4..=0xdf)
    {
        return scalar::decode_tabulated_cylinder_second_coordinate(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(name, "i_pnts" | "i_points") && matches!(head, 0x5b..=0xa3) {
        return named_positive_dict(body, offset).map(|(value, next)| (Some(value), next));
    }
    if head == 0x71 || (matches!(name, "i_pnts" | "i_points") && matches!(head, 0xb3 | 0xb9)) {
        return scalar::decode_in_lane(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(name, "u_params" | "v_params" | "params") {
        return named_positive_dict(body, offset).map(|(value, next)| (Some(value), next));
    }
    if name == "end_u_tangts" && head == 0x31 {
        return scalar::ieee7(body, offset, 0x40).map(|(value, next)| (Some(value), next));
    }
    if name == "end_uv_deriv" && matches!(head, 0x7d | 0x8f) {
        return named_positive_dict(body, offset).map(|(value, next)| (Some(value), next));
    }
    let next = offset.checked_add(7)?;
    (next <= body.len()).then_some((None, next))
}

fn named_positive_dict(body: &[u8], offset: usize) -> Option<(f64, usize)> {
    let prefix = *body.get(offset)?;
    if let Some(head) = scalar::positive_dict_head(prefix) {
        return scalar::ieee7_dict(body, offset, head);
    }
    // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
    let second = prefix.wrapping_sub(0x8b);
    let first = if second >= 0x80 { 0x3f } else { 0x40 };
    scalar::ieee7_with_prefix(body, offset, first, second)
}

#[derive(Debug, Default)]
struct ScalarBodyRefusal(Option<String>);

impl ScalarBodyRefusal {
    fn state(&mut self, reason: String) {
        self.0 = Some(reason);
    }

    fn reason(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

/// The declared slots of a bounded scalar body, in stored order, or `None` when
/// the body does not encode exactly its declared slots.
///
/// `docs/formats/creo_prt.md` states of this body that it "encodes its declared
/// slots sequentially; no byte may be skipped between slot encodings". A byte
/// that no scalar encoding defines therefore cannot be passed over, and that
/// line gives such a byte no width of its own. A body that states a byte no
/// encoding defines is refused; the record then takes the route a named value
/// that does not decode already takes.
///
/// The bounded scalar body obeys two further rules, shared with
/// [`sequential_named_local_system_slots`] and [`named_spline_scalar_slots`]:
///
/// * A body that ends before its declared count is refused. The format states
///   that the field "declares exactly `dimensions * count` scalar slots" and
///   that "[e]ach declared slot consumes one complete scalar token"
///   (`docs/formats/creo_prt.md`). A slot past the end of the body consumes no
///   token, so the body does not encode what it declares.
/// * A body with bytes left after its last declared slot is refused. The
///   format states no rule for such a byte in this field, so the decoder
///   invents none and refuses.
///
/// An unresolved slot is a slot whose token the body does encode and whose
/// value no lane defines. It is not a slot the body omits.
fn scalar_slots(
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<Option<f64>>> {
    let mut slots = Vec::new();
    let mut cursor = 0;
    while slots.len() < count {
        let Some((value, next)) = scalar::decode_in_lane(body, cursor, cache) else {
            refusal.state(scalar_body_refusal(body, count, slots.len(), cursor));
            return None;
        };
        slots.push(Some(value));
        cursor = next;
    }
    if cursor != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, cursor));
        return None;
    }
    Some(slots)
}

fn spline_frame_scalar_slots(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    count: usize,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Result<Vec<Option<f64>>, CodecError>> {
    let Some((decoded, consumed)) = scalar::decode_spline_frame_scalar_slots_prefix(body, count)
    else {
        refusal.state(scalar_body_refusal(body, count, 0, 0));
        return None;
    };
    if consumed != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, consumed));
        return None;
    }
    let mut values = match ctx.alloc_filled(count, None, "creo spline frame scalars") {
        Ok(values) => values,
        Err(error) => return Some(Err(error)),
    };
    for (slot, value) in values.iter_mut().zip(decoded) {
        *slot = Some(value);
    }
    Some(Ok(values))
}

fn bounded_envelope_body_len(body: &[u8]) -> Option<usize> {
    let scalar::DimensionedScalarHeader {
        slot_count,
        values_start,
        ..
    } = scalar::dimensioned_scalar_header(body)?;
    let mut refusal = ScalarBodyRefusal::default();
    let (_, consumed) =
        envelope_scalar_slots_prefix(&body[values_start..], slot_count, &mut refusal)?;
    values_start.checked_add(consumed)
}

fn envelope_scalar_slots(
    body: &[u8],
    count: usize,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<Option<f64>>> {
    let (slots, consumed) = envelope_scalar_slots_prefix(body, count, refusal)?;
    if consumed != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, consumed));
        return None;
    }
    Some(slots)
}

fn envelope_scalar_slots_prefix(
    body: &[u8],
    count: usize,
    refusal: &mut ScalarBodyRefusal,
) -> Option<(Vec<Option<f64>>, usize)> {
    let mut view = cadmpeg_core::decode::View::over_retained(body);
    let mut slots: Vec<Option<f64>> = Vec::new();
    while slots.len() < count {
        let cursor = view.position();
        let refuse = |refusal: &mut ScalarBodyRefusal, filled: usize| {
            refusal.state(scalar_body_refusal(body, count, filled, cursor));
        };
        let Some(head) = view.u8() else {
            refuse(refusal, slots.len());
            return None;
        };
        if let 0xe4..=0xe6 = head {
            let Some(&previous) = slots.last() else {
                refuse(refusal, slots.len());
                return None;
            };
            let Some((repeat, _)) = crate::psb::repeat_run(body, cursor, |_, _| None) else {
                refuse(refusal, slots.len());
                return None;
            };
            let Some(end) = slots.len().checked_add(repeat) else {
                refuse(refusal, slots.len());
                return None;
            };
            if end > count {
                refuse(refusal, slots.len());
                return None;
            }
            slots.resize(end, previous);
            continue;
        }
        let Some(value) = envelope_scalar(head, &mut view) else {
            refuse(refusal, slots.len());
            return None;
        };
        slots.push(Some(value));
    }
    Some((slots, view.position()))
}

fn envelope_scalar(head: u8, view: &mut cadmpeg_core::decode::View<'_>) -> Option<f64> {
    if let Some(angle) = scalar::sweep::angle(head) {
        return Some(angle);
    }
    if head == 0x0d {
        return scalar::named_constant(0x0d);
    }
    if head <= 0x02
        && view
            .unread()
            .first()
            .copied()
            .and_then(scalar::sweep::angle)
            .is_some()
    {
        return scalar::replaced_constant(head, view, scalar::sweep::angle)
            .filter(|value| value.is_finite());
    }
    crate::scalar::frame_scalar(head, view)
}

fn scalar_body_refusal(body: &[u8], count: usize, slot: usize, cursor: usize) -> String {
    match body.get(cursor) {
        Some(byte) => format!(
            "declares {count} scalar slots and states byte 0x{byte:02x} at slot {slot}, \
                     which no scalar form defines"
        ),
        None => format!(
            "declares {count} scalar slots and encodes {slot} in {} bytes",
            body.len()
        ),
    }
}

fn trailing_scalar_body_refusal(body: &[u8], count: usize, cursor: usize) -> String {
    format!(
        "declares {count} scalar slots and ends them at byte {cursor} of {}",
        body.len()
    )
}

type ScalarTokenSlot = (Option<f64>, Vec<u8>);

#[derive(Debug)]
struct ScalarTokenTable<'a> {
    slots: Vec<(Option<f64>, &'a [u8])>,
    consumed: usize,
}

fn scalar_slots_with_tokens_and_end<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    token_slots(body, count, |cursor| surface_row_token(body, cursor, cache))
}

fn surface_row_token(
    body: &[u8],
    cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    let next = cursor.checked_add(1_usize)?;
    if body[cursor] == 0x18 && next == body.len() {
        Some((0.0, next))
    } else {
        scalar::decode_in_surface_row_lane(body, cursor, cache)
    }
}

fn token_slots(
    body: &[u8],
    count: usize,
    read: impl Fn(usize) -> Option<(f64, usize)>,
) -> Option<ScalarTokenTable<'_>> {
    plane_envelope_run_slots(body, count, |cursor, _| {
        read(cursor).map(|(value, next)| (value, 1, next))
    })
}

fn plane_envelope_stateful_scalar_slots_with_tokens_and_end<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    if count != 10 {
        return plane_envelope_scalar_slots_with_tokens_and_end(body, count, cache);
    }
    plane_envelope_run_slots(body, count, |cursor, previous| {
        scalar::decode_stateful_scalar_run(
            body,
            cursor,
            previous,
            cache,
            scalar::StatefulScalarKind::Plane,
        )
    })
}

fn plane_envelope_run_slots(
    body: &[u8],
    count: usize,
    run: impl Fn(usize, Option<f64>) -> Option<(f64, usize, usize)>,
) -> Option<ScalarTokenTable<'_>> {
    let mut slots = Vec::new();
    let mut cursor = 0;
    let mut previous = None;
    while cursor < body.len() && slots.len() < count {
        let start = cursor;
        let (value, repeat, next) = run(cursor, previous)?;
        if !value.is_finite() || slots.len().checked_add(repeat)? > count {
            return None;
        }
        let raw = body.get(start..next)?;
        for _ in 0..repeat {
            slots.push((Some(value), raw));
        }
        previous = Some(value);
        cursor = next;
    }
    (slots.len() == count).then_some(ScalarTokenTable {
        slots,
        consumed: cursor,
    })
}

fn plane_envelope_scalar_slots_with_tokens_and_end<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    token_slots(body, count, |cursor| {
        if let Some(value) = plane_envelope_constant(*body.get(cursor)?) {
            return Some((value, cursor.checked_add(1)?));
        }
        let (value, next) = surface_row_token(body, cursor, cache)?;
        let token = body.get(cursor..next)?;
        Some((signed_world_coordinate(token).unwrap_or(value), next))
    })
}

fn plane_envelope_constant(head: u8) -> Option<f64> {
    matches!(head, 0x04 | 0x0d | 0x0e)
        .then(|| scalar::named_constant(head))
        .flatten()
}

fn plane_envelope_angular_scalar_slots_with_tokens_and_end<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    plane_envelope_run_slots(body, count, |cursor, previous| {
        if body.get(cursor) == Some(&0x0d) {
            return Some((plane_envelope_constant(0x0d)?, 1, cursor.checked_add(1)?));
        }
        scalar::sweep::run(body, cursor, previous, cache)
    })
}

fn complete_plane_envelope_slots<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    let slots = (count == 10)
        .then(|| plane_envelope_angular_scalar_slots_with_tokens_and_end(body, count, cache))
        .flatten()
        .or_else(|| plane_envelope_stateful_scalar_slots_with_tokens_and_end(body, count, cache))?;
    (slots.consumed == body.len()).then_some(slots)
}

/// The ten slots of a complete envelope whose scalars all carry their own
/// literal value.
fn plane_envelope_literal_slots<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    let slots = plane_envelope_scalar_slots_with_tokens_and_end(body, 10, cache)?;
    (slots.consumed == body.len()
        && slots
            .slots
            .iter()
            .all(|slot| slot.0.is_some_and(f64::is_finite)))
    .then_some(slots)
}

fn compact_plane_envelope_slots<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    let scalars = body.strip_prefix(&[0x0e])?;
    complete_plane_envelope_slots(scalars, 9, cache)
        .or_else(|| complete_plane_envelope_slots_with_final_positive_dict(scalars, 8, cache))
}

fn complete_standard_plane_envelope_slots<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    (body.first() != Some(&0x0e)).then_some(())?;
    let scalars = body.strip_suffix(&[0xf7, 0x0c]).unwrap_or(body);
    let stateful = complete_plane_envelope_slots(scalars, 10, cache);
    let literal = || plane_envelope_literal_slots(scalars, cache);
    if stateful
        .as_ref()
        .is_some_and(|slots| slots.slots[..4].iter().all(|slot| slot.0 == Some(1.0)))
    {
        literal().or(stateful)
    } else {
        stateful.or_else(literal)
    }
}

fn complete_plane_envelope_slots_with_final_positive_dict<'a>(
    body: &'a [u8],
    preceding_count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    let positive_start = body.len().checked_sub(7)?;
    let (value, end) = scalar::decode_positive_dict(body, positive_start)?;
    if end != body.len() {
        return None;
    }
    let mut slots = complete_plane_envelope_slots(&body[..positive_start], preceding_count, cache)?;
    slots.slots.push((Some(value), &body[positive_start..end]));
    slots.consumed = body.len();
    Some(slots)
}

fn plane_envelope_compound_close(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<usize>, CodecError> {
    for (offset, byte) in body.iter().enumerate() {
        if *byte != psb::token::COMPOUND_CLOSE {
            continue;
        }
        let bounded = &body[..offset];
        let slots = if bounded.first() == Some(&0x0e) {
            compact_plane_envelope_slots(bounded, cache)
        } else {
            complete_standard_plane_envelope_slots(bounded, cache)
        };
        let Some(slots) = slots else {
            continue;
        };
        let axis_aligned = plane_envelope_has_one_held_coordinate(&slots.slots);
        if axis_aligned
            || plane_envelope_boundary_has_local_system(ctx, body, offset, cache, losses)?
        {
            return Ok(Some(offset));
        }
    }
    Ok(None)
}

/// Whether exactly one coordinate has the same token in both corners, which
/// are the last six slots.
fn plane_envelope_has_one_held_coordinate(slots: &[(Option<f64>, &[u8])]) -> bool {
    let Some(corners) = slots.last_chunk::<6>() else {
        return false;
    };
    [(0_usize, 3_usize), (1_usize, 4_usize), (2_usize, 5_usize)]
        .into_iter()
        .filter(|&(a, b)| corners[a].1 == corners[b].1)
        .count()
        == 1
}

fn plane_envelope_boundary_has_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    envelope_close: usize,
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<bool, CodecError> {
    let Some(local_system_start) = envelope_close.checked_add(1) else {
        return Ok(false);
    };
    if local_system_start == body.len() {
        return Ok(false);
    }
    let Some((local_system_close, reading)) = plane_local_system_compound_close(
        ctx,
        body,
        local_system_start,
        body.len(),
        cache,
        losses,
    )?
    else {
        return Ok(false);
    };
    if matches!(reading, PlaneLocalSystemReading::Frame(..)) {
        return Ok(true);
    }
    let frame_body = &body[local_system_start..local_system_close];
    let Some(envelope) = scalar::sheet_frames::envelope(&body[..envelope_close], cache) else {
        return Ok(false);
    };
    Ok(matches!(
        scalar::sheet_frames::plane_with_envelope(frame_body, cache, &envelope),
        Some(scalar::sheet_frames::EnvelopeRotation::Unique(_))
    ))
}

fn slot_equality(first: &(Option<f64>, &[u8]), second: &(Option<f64>, &[u8])) -> Option<bool> {
    match (first.0, second.0) {
        (Some(first), Some(second)) => {
            let scale = first.abs().max(second.abs()).max(1.0);
            Some((first - second).abs() <= EPS_SURFACE_AGREEMENT * scale)
        }
        (None, None) if !first.1.is_empty() && !second.1.is_empty() => Some(first.1 == second.1),
        _ => None,
    }
}

fn sequential_named_local_system_slots(
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<Option<f64>>> {
    let (slots, cursor) = sequential_named_local_system_prefix(body, count, cache, refusal)?;
    if cursor != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, cursor));
        return None;
    }
    Some(slots)
}

fn sequential_named_local_system_prefix(
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<(Vec<Option<f64>>, usize)> {
    let mut slots = Vec::new();
    let mut cursor = 0;
    while cursor < body.len() && slots.len() < count {
        if body.get(cursor) == Some(&0xe7) {
            let (inherited_count, next) = compact_int(body, cursor.checked_add(1_usize)?)?;
            let inherited_count = usize::try_from(inherited_count).ok()?;
            if inherited_count == 0
                || slots
                    .len()
                    .checked_add(inherited_count)
                    .is_none_or(|end| end > count)
            {
                return None;
            }
            slots.extend(std::iter::repeat_n(None, inherited_count));
            cursor = next;
            continue;
        }
        if slots.len() == 5
            && body.get(cursor..cursor.checked_add(3_usize)?) == Some(&[0x18, 0xe5, 0x0f])
        {
            if slots
                .len()
                .checked_add(4_usize)
                .is_none_or(|end| end > count)
            {
                return None;
            }
            slots.extend([Some(0.0), Some(0.0), Some(0.0), Some(1.0)]);
            cursor = cursor.checked_add(3_usize)?;
            continue;
        }
        match scalar::decode_shared_local_system_token(
            body,
            cursor,
            true,
            true,
            count.checked_sub(slots.len())?,
            || {
                let (Some(next_cursor), Some(next_slot)) = (
                    cursor.checked_add(1_usize),
                    slots.len().checked_add(1_usize),
                ) else {
                    return false;
                };
                body.get(next_cursor)
                    .is_some_and(|byte| scalar::is_named_local_system_coordinate_opener(*byte))
                    && scalar::decode_named_local_system_coordinate(
                        body,
                        next_cursor,
                        next_slot,
                        cache,
                    )
                    .is_some()
            },
        ) {
            scalar::SharedLocalSystemToken::Matched(token_values, next) => {
                slots.extend(token_values.iter().copied().map(Some));
                cursor = next;
                continue;
            }
            scalar::SharedLocalSystemToken::Refuse => return None,
            scalar::SharedLocalSystemToken::NoMatch => {}
        }
        if let Some((value, next)) =
            scalar::decode_named_local_system_coordinate(body, cursor, slots.len(), cache)
        {
            slots.push(Some(value));
            cursor = next;
        } else {
            refusal.state(scalar_body_refusal(body, count, slots.len(), cursor));
            return None;
        }
    }
    if slots.len() != count {
        refusal.state(scalar_body_refusal(body, count, slots.len(), body.len()));
        return None;
    }
    Some((slots, cursor))
}

pub(crate) struct PlaneFrame {
    pub(crate) origin: Option<[f64; 3]>,
    pub(crate) u_axis: Option<UnitVector3>,
    pub(crate) normal: Option<UnitVector3>,
    pub(crate) cross_overflow: bool,
}

fn plane_unit_direction(value: [f64; 3], magnitude: f64) -> Option<UnitVector3> {
    let quotient = Vector3::from(value.map(|component| component / magnitude));
    UnitVector3::new(quotient).or_else(|| UnitVector3::normalized(Vector3::from(value)))
}

impl PlaneFrame {
    fn without_directions(origin: Option<[f64; 3]>) -> Self {
        Self {
            origin,
            u_axis: None,
            normal: None,
            cross_overflow: false,
        }
    }

    fn with_directions(
        origin: Option<[f64; 3]>,
        u_axis: Option<UnitVector3>,
        normal: Option<UnitVector3>,
    ) -> Self {
        match (u_axis, normal) {
            (Some(u_axis), Some(normal)) => Self {
                origin,
                u_axis: Some(u_axis),
                normal: Some(normal),
                cross_overflow: false,
            },
            _ => Self::without_directions(origin),
        }
    }

    pub(crate) fn normal(&self) -> Option<[f64; 3]> {
        self.normal.map(|direction| Vector3::from(direction).into())
    }

    pub(crate) fn u_axis(&self) -> Option<[f64; 3]> {
        self.u_axis.map(|direction| Vector3::from(direction).into())
    }
}

fn plane_frame(slots: &[Option<f64>]) -> PlaneFrame {
    let triple = |indices: [usize; 3]| {
        Some([
            slots.get(indices[0]).copied()??,
            slots.get(indices[1]).copied()??,
            slots.get(indices[2]).copied()??,
        ])
    };
    let origin = triple([9, 10, 11]);
    let (Some(first), Some(middle), Some(third)) =
        (triple([0, 1, 2]), triple([3, 4, 5]), triple([6, 7, 8]))
    else {
        return PlaneFrame::without_directions(origin);
    };
    let supports = [first, middle, third];
    let magnitudes = supports.map(|support| dot(support, support).sqrt());
    if magnitudes
        .into_iter()
        .filter(|magnitude| *magnitude <= EPS_PLANE_FRAME_NONZERO)
        .any(|magnitude| magnitude > EPS_PLANE_FRAME_ZERO)
    {
        return PlaneFrame::without_directions(origin);
    }
    let mut pairs = [(0, 1), (0, 2), (1, 2)]
        .into_iter()
        .filter(|(first, second)| {
            scalar::valid_equal_scale_orthogonal_directions(supports[*first], supports[*second])
        });
    let Some((first_index, second_index)) = pairs.next() else {
        return PlaneFrame::without_directions(origin);
    };
    if pairs.next().is_some() {
        return PlaneFrame::without_directions(origin);
    }
    let first = supports[first_index];
    let second = supports[second_index];
    let u_axis = plane_unit_direction(first, magnitudes[first_index]);
    // Fused multiply-add catches cross-component overflow at the f64 boundary.
    let normal_vec = [
        first[1].mul_add(second[2], -(first[2] * second[1])),
        first[2].mul_add(second[0], -(first[0] * second[2])),
        first[0].mul_add(second[1], -(first[1] * second[0])),
    ];
    if normal_vec.iter().any(|component| !component.is_finite()) {
        return PlaneFrame {
            cross_overflow: true,
            ..PlaneFrame::without_directions(origin)
        };
    }
    let magnitude = dot(normal_vec, normal_vec).sqrt();
    let normal = (magnitude > EPS_PLANE_FRAME_NONZERO)
        .then(|| plane_unit_direction(normal_vec, magnitude))
        .flatten();
    PlaneFrame::with_directions(origin, u_axis, normal)
}

fn plane_direct_frame(slots: &[Option<f64>]) -> PlaneFrame {
    plane_triple_frame(slots, [[0, 1, 2], [3, 4, 5], [6, 7, 8]])
}

fn plane_matrix_frame(slots: &[Option<f64>]) -> PlaneFrame {
    plane_triple_frame(slots, [[0, 3, 6], [1, 4, 7], [2, 5, 8]])
}

fn plane_triple_frame(slots: &[Option<f64>], axes: [[usize; 3]; 3]) -> PlaneFrame {
    let triple = |indices: [usize; 3]| {
        Some([
            slots.get(indices[0]).copied()??,
            slots.get(indices[1]).copied()??,
            slots.get(indices[2]).copied()??,
        ])
    };
    let origin = triple([9, 10, 11]);
    let (Some(u_axis), Some(zero_rank), Some(normal)) =
        (triple(axes[0]), triple(axes[1]), triple(axes[2]))
    else {
        return PlaneFrame::without_directions(origin);
    };
    if zero_rank.into_iter().any(|value| value != 0.0)
        || !scalar::valid_equal_scale_orthogonal_directions(u_axis, normal)
    {
        return PlaneFrame::without_directions(origin);
    }
    let u_magnitude = dot(u_axis, u_axis).sqrt();
    let normal_magnitude = dot(normal, normal).sqrt();
    PlaneFrame::with_directions(
        origin,
        plane_unit_direction(u_axis, u_magnitude),
        plane_unit_direction(normal, normal_magnitude),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PlaneLocalSystemReading {
    Frame(
        cadmpeg_ir::scalar::FiniteVector<12>,
        scalar::PlaneSupportFrameLayout,
    ),
    Refused(&'static str),
    Unread,
}

impl PlaneLocalSystemReading {
    fn frame(
        self,
    ) -> Option<(
        cadmpeg_ir::scalar::FiniteVector<12>,
        scalar::PlaneSupportFrameLayout,
    )> {
        match self {
            Self::Frame(slots, layout) => Some((slots, layout)),
            Self::Refused(_) | Self::Unread => None,
        }
    }
}

pub(crate) fn complete_plane_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    Option<(
        cadmpeg_ir::scalar::FiniteVector<12>,
        scalar::PlaneSupportFrameLayout,
    )>,
    CodecError,
> {
    let reading = plane_local_system_reading(ctx, body, cache, losses)?;
    if let PlaneLocalSystemReading::Refused(reason) = reading {
        losses.push(crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.note(reason));
    }
    Ok(reading.frame())
}

/// The most bytes of the linkage at the end of a plane frame: `e1 f7` and a
/// reference of one or two bytes, as [`psb::reference_id`] reads it. With the
/// three-byte form of [`psb::wide_reference_id`] the linkage takes five bytes.
const PLANE_LINKAGE_MAX: usize = 4;

pub(crate) fn plane_local_system_reading(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneLocalSystemReading, CodecError> {
    let mut linkage_view = cadmpeg_core::decode::View::over_retained(body);
    for close in (0..body.len()).rev().take(PLANE_LINKAGE_MAX).rev() {
        if linkage_view.seek(close).is_none()
            || linkage_view.u8() != Some(0xe1)
            || linkage_view.u8() != Some(psb::token::ENTITY_REF)
        {
            continue;
        }
        let Some(ref_start) = close.checked_add(2_usize) else {
            continue;
        };
        let Ok((reference, end)) = psb::reference_id(body, ref_start) else {
            continue;
        };
        if reference == 0 || end != body.len() {
            continue;
        }
        if let Some(Ok(values)) = scalar::decode_compact_plane_rotation(&body[..close], cache) {
            return Ok(PlaneLocalSystemReading::Frame(
                values,
                scalar::PlaneSupportFrameLayout::CompactRotation,
            ));
        }
    }
    let compact_body = body.strip_suffix(&[0xe1]).unwrap_or(body);
    let rotation = scalar::decode_compact_plane_rotation(body, cache);
    let rotation = match rotation {
        Some(Ok(values)) => Some(Ok(values)),
        other => scalar::decode_compact_plane_rotation(compact_body, cache).or(other),
    };
    let retry_with_zero_tail = |candidate: &[u8]| {
        let prefix = candidate.strip_suffix(&[0x00, 0x0c, 0x98])?;
        let capacity = prefix.len().checked_add(1_usize)?;
        let mut normalized = Vec::with_capacity(capacity);
        normalized.extend_from_slice(prefix);
        normalized.push(0x18);
        Some(normalized)
    };
    if let Some(rotation) = rotation {
        return Ok(match rotation {
            Ok(values) => PlaneLocalSystemReading::Frame(
                values,
                scalar::PlaneSupportFrameLayout::CompactRotation,
            ),
            Err(reason) => {
                if let Some(normalized) = retry_with_zero_tail(compact_body) {
                    return plane_local_system_reading(ctx, &normalized, cache, losses);
                }
                PlaneLocalSystemReading::Refused(reason)
            }
        });
    }
    if let Some((slots, layout)) =
        scalar::decode_plane_support_local_system(ctx, body, cache, losses)?
    {
        return Ok(PlaneLocalSystemReading::Frame(slots, layout));
    }
    let frame_body = body.strip_suffix(&[0xe1]).unwrap_or(body);
    if frame_body.len() != body.len() {
        if let Some((slots, layout)) =
            scalar::decode_plane_support_local_system(ctx, frame_body, cache, losses)?
        {
            return Ok(PlaneLocalSystemReading::Frame(slots, layout));
        }
    }
    if let Some(normalized) = retry_with_zero_tail(frame_body) {
        return plane_local_system_reading(ctx, &normalized, cache, losses);
    }
    Ok(PlaneLocalSystemReading::Unread)
}

#[cfg(test)]
pub(crate) fn plane_local_systems(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    plane_local_systems_for_rows_with_parameters_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        &rows(payload),
        &parameter_records_with_losses(ctx, payload, losses)?,
        losses,
    )
}

pub(crate) fn plane_local_systems_for_rows_with_parameters_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    rows: &[SurfaceRow],
    parameters: &[SurfaceParameterRecord],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    struct Candidate<'a> {
        scanner_owned: bool,
        fallback_owned: bool,
        body: &'a [u8],
        slots: [Option<f64>; 12],
        layout: Option<scalar::PlaneSupportFrameLayout>,
        simple: bool,
        offset: usize,
        angular_loss: AngularLoss,
        refusal: Option<&'static str>,
    }

    #[derive(PartialEq)]
    enum AngularLoss {
        Recorded,
        None,
    }

    let headers = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind == SurfaceKind::Plane)
        .map(|(index, row)| {
            let row_end = index
                .checked_add(1_usize)
                .and_then(|next| rows.get(next))
                .map_or(payload.len(), |next| next.offset);
            (row, row_end)
        });
    let mut systems = Vec::new();
    for (row, row_end) in headers {
        let Some(envelope_start) = positional_body_start(payload, row) else {
            continue;
        };
        if let Some(plane) = plane_rows::read_row(payload, row, envelope_start, row_end) {
            systems.push(complete_row_local_system(row, envelope_start, &plane)?);
            continue;
        }
        let parameter = unique_surface_parameter(parameters, row.id)
            .filter(|parameter| parameter.offset == row.offset);
        let parameter_close = parameter
            .filter(|parameter| parameter.boundary == SurfaceBodyBoundary::CompoundClose)
            .and_then(|parameter| parameter.body_offset.checked_add(parameter.body.len()));
        let scanner_close = first_compound_close(payload, envelope_start, row_end);
        let envelope_closes = match (scanner_close, parameter_close) {
            (Some(first), Some(second)) if first < second => [Some(first), Some(second)],
            (Some(first), Some(second)) if second < first => [Some(second), Some(first)],
            (Some(first), Some(_)) => [Some(first), None],
            (Some(first), None) | (None, Some(first)) => [Some(first), None],
            (None, None) => [None, None],
        };
        let mut row_systems = Vec::new();
        for envelope_close in envelope_closes.into_iter().flatten() {
            let Some(chunk_start) = envelope_close.checked_add(1_usize) else {
                continue;
            };
            let Some((chunk_end, reading)) = plane_local_system_compound_close(
                ctx,
                payload,
                chunk_start,
                row_end,
                cache,
                losses,
            )?
            else {
                continue;
            };
            if chunk_end <= chunk_start {
                continue;
            }
            let body = &payload[chunk_start..chunk_end];
            let refusal = match reading {
                PlaneLocalSystemReading::Refused(reason) => Some(reason),
                PlaneLocalSystemReading::Frame(..) | PlaneLocalSystemReading::Unread => None,
            };
            let decoded = reading.frame();
            let losses_before_arbitration = losses.len();
            let decoded = plane_frame_by_envelope(
                decoded,
                payload
                    .get(envelope_start..envelope_close)
                    .unwrap_or_default(),
                body.strip_suffix(&[0xe1]).unwrap_or(body),
                (row.id, chunk_start),
                cache,
                losses,
            );
            let mut angular_loss = if losses.len() > losses_before_arbitration {
                AngularLoss::Recorded
            } else {
                AngularLoss::None
            };
            let slots = decoded
                .as_ref()
                .map_or([None; 12], |(slots, _)| slots.get().map(Some));
            let layout = decoded.as_ref().map(|(_, layout)| *layout);
            let frame_body = body.strip_suffix(&[0xe1]).unwrap_or(body);
            if decoded.is_none()
                && scalar::sheet_frames::plane(frame_body, cache)
                    .is_some_and(|frame| frame.is_err())
            {
                angular_loss = AngularLoss::Recorded;
                losses.push(crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.note(format!(
                    "Plane {} local system at payload byte {} fails complete angular rotation-field admission; its bytes remain native",
                    row.id, chunk_start,
                )));
            }
            let simple = matches!(frame_body.first(), Some(0x0f | 0x10 | 0x18))
                && frame_body.len() <= 24
                && !frame_body
                    .iter()
                    .any(|byte| matches!(byte, 0xe0..=0xe2 | 0xf1 | 0xf2 | 0xf7 | 0xf8));
            row_systems.push(Candidate {
                scanner_owned: Some(envelope_close) == scanner_close,
                fallback_owned: Some(envelope_close) == scanner_close.or(parameter_close),
                body,
                slots,
                layout,
                simple,
                offset: chunk_start,
                angular_loss,
                refusal,
            });
        }
        let has_complete = row_systems
            .iter()
            .any(|candidate| candidate.layout.is_some());
        let has_complete_scanner = row_systems
            .iter()
            .any(|candidate| candidate.layout.is_some() && candidate.scanner_owned);
        for candidate in row_systems {
            let selected = if has_complete_scanner {
                candidate.layout.is_some() && candidate.scanner_owned
            } else if has_complete {
                candidate.layout.is_some()
            } else {
                candidate.fallback_owned
            };
            if selected {
                if candidate.layout.is_none() && candidate.angular_loss == AngularLoss::None {
                    losses.push(match candidate.refusal {
                        Some(reason) => crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.note(format!(
                            "Plane {} local system at byte {}: {reason}; its bytes remain native",
                            row.id, candidate.offset
                        )),
                        None => crate::loss::CreoLossCode::PlaneLocalSystemUnresolved.note(format!(
                            "Plane {} local system at byte {} has no complete admitted scalar frame; its bytes remain native",
                            row.id, candidate.offset
                        )),
                    });
                }
                let body = candidate.body.to_vec();
                let system = PlaneLocalSystem {
                    surface_id: row.id,
                    body,
                    slots: candidate.slots,
                    layout: candidate.layout,
                    classification: if candidate.simple {
                        LocalSystemClassification::Simple
                    } else {
                        LocalSystemClassification::Unclassified
                    },
                    row_offset: row.offset,
                    offset: candidate.offset,
                };
                systems.push(system);
            }
        }
    }
    Ok(systems)
}

fn plane_charts_agree(
    first: ([f64; 3], [f64; 3], [f64; 3]),
    second: ([f64; 3], [f64; 3], [f64; 3]),
) -> bool {
    [first.0, first.1, first.2]
        .into_iter()
        .zip([second.0, second.1, second.2])
        .all(|(a, b)| {
            a.into_iter().zip(b).all(|(a, b)| {
                (a - b).abs() <= scalar::EPS_SUPPORT_FRAME_AGREEMENT * a.abs().max(b.abs()).max(1.0)
            })
        })
}

fn complete_row_local_system(
    row: &SurfaceRow,
    body_start: usize,
    plane: &plane_rows::PlaneRow<'_>,
) -> Result<PlaneLocalSystem, CodecError> {
    Ok(PlaneLocalSystem {
        surface_id: row.id,
        body: plane.frame_body.to_vec(),
        slots: plane.frame.get().map(Some),
        layout: Some(scalar::PlaneSupportFrameLayout::RotationColumns),
        classification: LocalSystemClassification::StoredRow,
        row_offset: row.offset,
        offset: body_start
            .checked_add(plane.frame_start)
            .ok_or_else(|| CodecError::malformed("plane frame offset exceeds the address range"))?,
    })
}

fn complete_row_envelope(
    row: &SurfaceRow,
    body_start: usize,
    plane: &plane_rows::PlaneRow<'_>,
) -> PlaneEnvelopeRecord {
    let [u0, v0, u1, v1, x0, y0, z0, x1, y1, z1] = plane.envelope;
    PlaneEnvelopeRecord {
        surface_id: row.id,
        body: plane.envelope_body.to_vec(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[Some(u0), Some(v0)], [Some(u1), Some(v1)]],
            corners_3d: [
                [Some(x0), Some(y0), Some(z0)],
                [Some(x1), Some(y1), Some(z1)],
            ],
        },
        corner_coordinate_equal: std::array::from_fn(|axis| {
            let low = axis
                .checked_add(4)
                .and_then(|slot| plane.envelope.get(slot))
                .copied();
            let high = axis
                .checked_add(7)
                .and_then(|slot| plane.envelope.get(slot))
                .copied();
            slot_equality(&(low, &[]), &(high, &[]))
        }),
        scalar_tokens: plane
            .tokens
            .iter()
            .map(|token| token.to_vec().into())
            .collect(),
        row_offset: row.offset,
        offset: body_start,
    }
}

type PlaneFrameReading = Option<(
    cadmpeg_ir::scalar::FiniteVector<12>,
    scalar::PlaneSupportFrameLayout,
)>;

fn plane_reading_chart(
    slots: cadmpeg_ir::scalar::FiniteVector<12>,
    layout: scalar::PlaneSupportFrameLayout,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let frame = PlaneLocalSystem {
        surface_id: 0,
        body: Vec::new(),
        slots: slots.get().map(Some),
        layout: Some(layout),
        classification: LocalSystemClassification::Unclassified,
        row_offset: 0,
        offset: 0,
    }
    .frame();
    let direction = |value: UnitVector3| -> [f64; 3] { Vector3::from(value).into() };
    Some((
        frame.origin?,
        direction(frame.u_axis?),
        direction(frame.normal?),
    ))
}

fn plane_reading_reproduces_envelope(
    chart: ([f64; 3], [f64; 3], [f64; 3]),
    envelope: &[f64; 10],
) -> bool {
    let (origin, first, normal) = chart;
    let second = cross(normal, first);
    scalar::sheet_frames::chart_reproduces_envelope(envelope, origin, first, second)
}

fn plane_frame_by_envelope(
    decoded: PlaneFrameReading,
    envelope: &[u8],
    frame_body: &[u8],
    (plane, offset): (u32, usize),
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> PlaneFrameReading {
    let Some(envelope) = scalar::sheet_frames::envelope(envelope, cache) else {
        return decoded;
    };
    let angular = match scalar::sheet_frames::plane_with_envelope(frame_body, cache, &envelope) {
        Some(scalar::sheet_frames::EnvelopeRotation::Unique(angular)) => angular,
        Some(scalar::sheet_frames::EnvelopeRotation::Ambiguous) => {
            losses.push(crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.note(format!(
                "Plane {plane} local system at payload byte {offset}: multiple angular rotation sign assignments reproduce the envelope extrema; no frame is chosen and its bytes remain native",
            )));
            return None;
        }
        None => return decoded,
    };
    let rotation = scalar::PlaneSupportFrameLayout::RotationColumns;
    let Some((slots, layout)) = decoded else {
        return Some((angular, rotation));
    };
    let Some(production) = plane_reading_chart(slots, layout) else {
        return Some((angular, rotation));
    };
    let angular_chart = plane_reading_chart(angular, rotation);
    if !plane_reading_reproduces_envelope(production, &envelope) {
        return Some((angular, rotation));
    }
    let same = angular_chart.is_some_and(|chart| plane_charts_agree(chart, production));
    if same {
        return Some((slots, layout));
    }
    losses.push(crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.note(format!(
        "Plane {plane} local system at payload byte {offset}: an angular rotation and a support-frame production both reproduce the envelope extrema with different charts; neither is chosen and its bytes remain native",
    )));
    None
}

#[cfg(test)]
pub(crate) fn plane_envelopes_with_losses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    plane_envelopes_for_rows(ctx, payload, &rows(payload), losses, |_| true)
}

/// The record of nine, ten or six slots: a compact prefix, planar bounds or
/// nothing, then two corners.
fn plane_envelope_record(
    surface_id: u32,
    row_offset: usize,
    offset: usize,
    body: &[u8],
    slots: &ScalarTokenTable<'_>,
) -> Option<PlaneEnvelopeRecord> {
    let slots = &slots.slots;
    let (leading, corners) = slots.split_at(slots.len().checked_sub(6_usize)?);
    let [c0, c1, c2, c3, c4, c5] = corners else {
        return None;
    };
    let corners_3d = [[c0.0, c1.0, c2.0], [c3.0, c4.0, c5.0]];
    Some(PlaneEnvelopeRecord {
        surface_id,
        body: body.to_vec(),
        envelope: match leading {
            [a, b, c] => PlaneEnvelope::Compact {
                prefix: [a.0, b.0, c.0],
                corners_3d,
            },
            [u0, v0, u1, v1] => PlaneEnvelope::Standard {
                bounds_2d: [[u0.0, v0.0], [u1.0, v1.0]],
                corners_3d,
            },
            _ => PlaneEnvelope::Standard {
                bounds_2d: [[None; 2]; 2],
                corners_3d,
            },
        },
        corner_coordinate_equal: [
            slot_equality(c0, c3),
            slot_equality(c1, c4),
            slot_equality(c2, c5),
        ],
        scalar_tokens: slots.iter().map(|(_, raw)| raw.to_vec().into()).collect(),
        row_offset,
        offset,
    })
}

#[cfg(test)]
pub(crate) fn plane_envelopes_for_rows(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    all_rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    include: impl Fn(&SurfaceRow) -> bool,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    plane_envelopes_for_rows_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        all_rows,
        losses,
        include,
        true,
    )
}

pub(crate) fn plane_envelopes_for_rows_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    all_rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    include: impl Fn(&SurfaceRow) -> bool,
    complete_rows: bool,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    let mut envelopes = Vec::new();
    for (index, row) in all_rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind == SurfaceKind::Plane && include(row))
    {
        let row_end = index
            .checked_add(1_usize)
            .and_then(|next| all_rows.get(next))
            .map_or(payload.len(), |next| next.offset);
        let positional = match positional_body_start(payload, row) {
            Some(body_start) => positional_plane_envelope(
                ctx,
                cache,
                payload,
                row,
                body_start..row_end,
                losses,
                complete_rows,
            )?,
            None => None,
        };
        envelopes.extend(
            positional.or_else(|| named_plane_outline(cache, payload, row, row_end, losses)),
        );
    }
    envelopes.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(envelopes)
}

fn positional_plane_envelope(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    row: &SurfaceRow,
    span: Range<usize>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    complete_rows: bool,
) -> Result<Option<PlaneEnvelopeRecord>, CodecError> {
    let start = span.start;
    if let Some(plane) = complete_rows
        .then(|| plane_rows::read_row(payload, row, start, span.end))
        .flatten()
    {
        return Ok(Some(complete_row_envelope(row, start, &plane)));
    }
    let Some(body) = payload.get(span) else {
        return Ok(None);
    };
    let Some(close) = surface_body_compound_close(ctx, SurfaceKind::Plane, body, cache, losses)?
    else {
        return Ok(None);
    };
    let body = &body[..close];
    let slots = if body.first() == Some(&0x0e) {
        compact_plane_envelope_slots(body, cache)
    } else {
        complete_standard_plane_envelope_slots(body, cache)
            .or_else(|| compact_plane_envelope_suffix(body, cache))
    };
    if slots.is_none() {
        losses.push(crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note(format!(
            "Plane {} envelope at byte {start} has no complete admitted scalar frame; its bytes remain native",
            row.id
        )));
    }
    Ok(slots.and_then(|slots| plane_envelope_record(row.id, row.offset, start, body, &slots)))
}

fn named_plane_outline(
    cache: &scalar::ScalarCache,
    payload: &[u8],
    row: &SurfaceRow,
    row_end: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<PlaneEnvelopeRecord> {
    const NAMED_OUTLINE: &[u8] = b"outline\0\xf9\x02\x03";
    let named_end =
        find_in(payload, b"srf_prim_ptr(", row.offset, row_end).map_or(row_end, |prototype| {
            payload[..prototype]
                .strip_suffix(&[psb::token::NAMED_RECORD, 0x00])
                .map_or(prototype, <[u8]>::len)
        });
    let start =
        find_in(payload, NAMED_OUTLINE, row.offset, named_end)?.checked_add(NAMED_OUTLINE.len())?;
    let field = &payload[start..named_end];
    let field =
        named_record_boundary(SurfaceKind::Plane, field, cache).map_or(field, |end| &field[..end]);
    let Some(slots) = scalar_slots_with_tokens_and_end(field, 6, cache)
        .filter(|slots| slots.consumed == field.len())
    else {
        losses.push(crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note(format!(
            "Plane {} named outline at byte {start} has no complete six-scalar frame; its bytes remain native",
            row.id
        )));
        return None;
    };
    plane_envelope_record(row.id, row.offset, start, field, &slots)
}

fn compact_plane_envelope_suffix<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    let tokens = scalar_tokens(SurfaceKind::Plane, body, cache);
    let frames = scalar_frames(&tokens);
    let frame = terminal_scalar_frame_of(body, &frames)?;
    if frame.offset == 0 || frame.slots.len() != 9 {
        return None;
    }
    let suffix = &body[frame.offset..];
    plane_envelope_scalar_slots_with_tokens_and_end(suffix, 9, cache)
        .filter(|slots| slots.consumed == suffix.len())
}

/// The signed first-coordinate lane value of a complete eight-byte `2d` or
/// `46` world-coordinate token.
fn signed_world_coordinate(token: &[u8]) -> Option<f64> {
    let first = match token.first()? {
        0x2d => 0x40,
        0x46 => 0xc0,
        _ => return None,
    };
    scalar::ieee8(token, 0, first)
        .filter(|(_, end)| *end == token.len())
        .map(|(value, _)| value)
}

fn named_prototype_headers(payload: &[u8]) -> impl Iterator<Item = (usize, &[u8], usize)> {
    let mut search = 0;
    std::iter::from_fn(move || {
        let record_start = find(payload, b"srf_prim_ptr(", search)?;
        let family_start = record_start.checked_add(b"srf_prim_ptr(".len())?;
        let close = find(payload, b")\0", family_start)?;
        search = close.checked_add(2_usize)?;
        Some((record_start, &payload[family_start..close], close))
    })
}

pub(crate) fn prototype_count(payload: &[u8]) -> usize {
    let named = named_prototype_headers(payload)
        .filter(|(_, family_bytes, _)| {
            std::str::from_utf8(family_bytes)
                .ok()
                .and_then(SurfacePrototypeFamily::from_known_name)
                .is_some()
        })
        .count();
    let mut total = named;
    let mut start = 0_usize;
    while let Some(record) = find(payload, b"srf_prim_ptr\0", start) {
        let Some(next_start) = record.checked_add(b"srf_prim_ptr\0".len()) else {
            break;
        };
        start = next_start;
        let end = find(payload, b"srf_prim_ptr\0", start).unwrap_or(payload.len());
        let Some(kind_label) = find_in(payload, b"geom_type\0", start, end) else {
            continue;
        };
        if kind_label
            .checked_add(b"geom_type\0".len())
            .and_then(|at| payload.get(at))
            .and_then(|value| SurfaceKind::from_byte(*value))
            .is_some()
        {
            let Some(next) = total.checked_add(1_usize) else {
                break;
            };
            total = next;
        }
    }
    total
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ApexConeHalfAngle(PositiveAngle);

impl ApexConeHalfAngle {
    pub(crate) fn new(value: f64) -> Option<Self> {
        (value < std::f64::consts::FRAC_PI_2).then_some(())?;
        PositiveAngle::new(value).map(Self)
    }
    pub(crate) fn get(self) -> PositiveAngle {
        self.0
    }
}

fn id_ending_at(payload: &[u8], type_offset: usize) -> Option<(u32, usize)> {
    let field = payload.get(..type_offset)?;
    [2, 1].into_iter().find_map(|length| {
        let start = type_offset.checked_sub(length)?;
        let (value, end) = compact_int(field, start)?;
        (end == type_offset).then_some((value, start))
    })
}

#[cfg(test)]
mod tests;
