// SPDX-License-Identifier: Apache-2.0
//! Surface namespace rows and prototype parameters.
//!
//! A [`SurfaceRow`] identifies a surface family and its feature, orientation,
//! boundary, and namespace links. A named prototype locates its adjacent first
//! positional instance.

pub(crate) mod arrays;
pub(crate) mod bends;
pub(crate) mod cylinder_frame_readers;
pub(crate) mod fillet;
pub(crate) mod owners;
pub(crate) mod revolution;
pub(crate) mod row_prefix;
mod ruled_arc_z;

use crate::decode::uniqueness::exactly_one;
use cadmpeg_core::bytes::{find_from as find, find_in};
use cadmpeg_core::decode::{bounded_len, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveAngle, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use crate::layout::type24_first_coordinate_bounded_round as type24_round;
use crate::layout::type24_segmented_first_coordinate_bounded_round as type24_seg;
use crate::psb::{self, compact_int};
use crate::scalar;
use crate::vecmath::local_system_lanes;
use row_prefix::positional_body_start;
use std::collections::{BTreeMap, BTreeSet};

const EPS_CYLINDER_GEOMETRY_RELATIVE: f64 = 1.0e-9;
const EPS_CYLINDER_GEOMETRY_MIN: f64 = 1.0e-12;
const EPS_PLANE_FRAME_NONZERO: f64 = 1.0e-6;
const EPS_PLANE_FRAME_ZERO: f64 = 1.0e-9;
const EPS_PLANE_FRAME_SCALE: f64 = 1.0e-9;
const EPS_PLANE_FRAME_ORTHOGONAL: f64 = 1.0e-9;
const EPS_SURFACE_AGREEMENT: f64 = 1.0e-9;
const EPS_SURFACE_NONZERO: f64 = 1.0e-12;
const EPS_FRAME_AGREEMENT: f64 = 1.0e-10;
const EPS_TORUS_FRAME_COLUMN_DOT: f64 = 1.0e-10;
const EPS_AXIS_COMPONENT_NONZERO: f64 = 1.0e-9;
const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;
const EPS_SUPPORT_ORTHOGONALITY: f64 = 1.0e-9;
const EPS_CONE_OPERAND_POSITION: f64 = 1.0e-12;
const EPS_CONE_OPERAND_DIRECTION: f64 = 1.0e-12;
const EPS_CONE_OPERAND_ANGLE: f64 = 1.0e-12;

/// Surface family encoded by an `srf_array` row's `geom_type` byte.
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
    /// Linear-extrusion family, with its encoding variant.
    Extrusion(ExtrusionVariant),
}

impl SurfaceKind {
    /// Compare surface families without the extrusion encoding variant.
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
            Self::Extrusion(ExtrusionVariant::Linear) => 0x2a,
            Self::Extrusion(ExtrusionVariant::TabulatedCylinder) => 0x2c,
        }
    }
}

/// Encoding variant of an extrusion surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtrusionVariant {
    /// `geom_type = 0x2a`.
    Linear,
    /// `geom_type = 0x2c`.
    TabulatedCylinder,
}

/// Admitted surface-row boundary codes.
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

/// One `srf_array` row whose fixed prefix passed the row grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceRow {
    /// The row's `geom_id`: the surface's identifier in the `srf_array`
    /// namespace, referenced by curve `F0`/`F1` face fields and by
    /// `next_surface` links.
    pub(crate) id: u32,
    /// The row's surface family, from `geom_type`.
    pub(crate) kind: SurfaceKind,
    /// The `feat_id` compact integer: the feature that generated this
    /// surface, joining `AllFeatur`/`MdlStatus` feature rows.
    pub(crate) feature_id: u32,
    /// `true` when the row's orientation byte is `0xf6` (reversed), `false`
    /// when it is `0x01` (as-stored orientation).
    pub(crate) reversed: bool,
    /// The row's `boundary_type` byte: one of `0x00`, `0x01`, `0x06`, `0x08`,
    /// or `0xf6`.
    pub(crate) boundary_type: BoundaryType,
    /// The `next_geom_ptr` compact integer: the identifier of the next
    /// `srf_array` row in this namespace's link chain.
    pub(crate) next_surface: u32,
    /// Byte offset of the row's `geom_id` field in the original stream.
    pub(crate) offset: usize,
}

/// Return the surface row for `id` only when the namespace contains one match.
pub(crate) fn unique_surface_row(rows: &[SurfaceRow], id: u32) -> Option<&SurfaceRow> {
    let mut matches = rows.iter().filter(|row| row.id == id);
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}

/// Named `srf_prim_ptr(<kind>)` prototype family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SurfacePrototypeFamily {
    /// Plane prototype.
    Plane,
    /// Cylinder prototype.
    Cylinder,
    /// Cone prototype.
    Cone,
    /// Torus or sphere prototype.
    Torus(TorusLabel),
    /// Spline-surface prototype.
    Spline(SplineLabel),
    /// Fillet-surface prototype.
    Fillet(FilletLabel),
    /// Surface-of-extrusion prototype.
    Extrusion(ExtrusionLabel),
    /// Structurally valid family name outside the defined set.
    Other(String),
}

/// Exact torus-family label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TorusLabel {
    Torus,
    Sphere,
}

/// Exact spline-family label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplineLabel {
    Spline,
    Splsrf,
}

/// Exact fillet-family label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilletLabel {
    Fillet,
    FilletSrf,
}

/// Exact extrusion-family label.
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

    /// Exact family name inside `srf_prim_ptr(<family>)`.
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

/// Typed wrapper carried by a named surface-prototype parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceNamedValue {
    /// Present named field with an empty body.
    Empty,
    /// One compact integer.
    CompactInt(u32),
    /// Count-bounded compact-integer array.
    CompactIntArray(Vec<u32>),
    /// Count consecutive entity IDs beginning at one stored reference.
    ContiguousEntityReferences(Vec<u32>),
    /// Dimensioned `f9` scalar body.
    ScalarArray(arrays::DimensionedScalars),
    /// Counted `f8` scalar body.
    CountedScalarArray(arrays::CountedScalars),
    /// One or more consecutive scalar tokens.
    ScalarSequence(Vec<f64>),
    /// Exact bytes of a wrapper that is not structurally defined.
    Opaque(Vec<u8>),
}

/// One selected named parameter inside a surface prototype.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceNamedParameter {
    /// Named-record field name.
    pub(crate) name: String,
    /// Typed interpretation of the field body.
    pub(crate) value: SurfaceNamedValue,
    /// Exact field body bytes.
    pub(crate) body: Vec<u8>,
    /// Byte offset of the named-record header.
    pub(crate) offset: usize,
    /// Byte offset of the first value byte.
    pub(crate) value_offset: usize,
}

/// Bounded `srf_prim_ptr(<kind>)` prototype and its named parameters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfacePrototypeRecord {
    /// Surface family named by the prototype label.
    pub(crate) family: SurfacePrototypeFamily,
    /// Selected named parameters in byte order.
    pub(crate) parameters: Vec<SurfaceNamedParameter>,
    /// Byte offset of the prototype label.
    pub(crate) offset: usize,
}

impl SurfacePrototypeRecord {
    /// Return the unique selected parameter with `name`.
    pub(crate) fn field(&self, name: &str) -> Option<&SurfaceNamedParameter> {
        let mut fields = self.parameters.iter().filter(|field| field.name == name);
        let field = fields.next()?;
        fields.next().is_none().then_some(field)
    }

    /// Project the knot vector from its complete named cubic curve owner.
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

    /// Return the chart-origin vector carried by a `tab_cyl` local system.
    pub(crate) fn tabulated_cylinder_chart_origin(&self) -> Option<[f64; 3]> {
        if self.family != SurfacePrototypeFamily::Extrusion(ExtrusionLabel::TabulatedCylinder) {
            return None;
        }
        let SurfaceNamedValue::ScalarArray(array) = &self.field("local_sys")?.value else {
            return None;
        };
        if array.dimensions() != 4 || array.count() != 3 {
            return None;
        }
        let values = array.values();
        if values.iter().all(|value| value.is_some_and(f64::is_finite)) {
            return Some([values[9]?, values[10]?, values[11]?]);
        }
        let compact_chart = values[..7]
            .iter()
            .all(|value| value.is_some_and(|value| value == 0.0))
            && values[7..10]
                .iter()
                .all(|value| value.is_some_and(f64::is_finite))
            && values[10..12].iter().all(Option::is_none);
        compact_chart.then_some([values[7]?, values[8]?, values[9]?])
    }

    /// Return the four contiguous control-point IDs in a `tab_cyl` prototype.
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

/// Structural boundary that terminates a positional surface parameter body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceBodyBoundary {
    /// `e3` compound-close byte.
    CompoundClose,
    /// Start of the next validated positional surface row.
    NextRow,
    /// Start of the next named record.
    NamedRecord,
    /// End of the containing section.
    SectionEnd,
}

/// Bounded analytic parameter body from one positional `srf_array` row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterRecord {
    /// Owning `srf_array` geometry identifier.
    pub(crate) surface_id: u32,
    /// Exact bytes after `next_geom_ptr` and before the structural boundary.
    pub(crate) body: Vec<u8>,
    /// Decoded scalar tokens with byte spans relative to `body`.
    pub(crate) scalar_tokens: Vec<SurfaceParameterScalar>,
    /// Exact byte spans not owned by a recognized scalar token.
    pub(crate) opaque_spans: Vec<SurfaceParameterOpaqueSpan>,
    /// Maximal contiguous scalar-token frames in byte order.
    pub(crate) scalar_frames: Vec<SurfaceParameterScalarFrame>,
    /// Row kind and its decoded carrier, when available.
    pub(crate) carrier: SurfaceParameterCarrier,
    pub(crate) type26_minor_radius: InlineType26MinorRadius,
    /// Structural form that bounded the body.
    pub(crate) boundary: SurfaceBodyBoundary,
    /// Byte offset of the positional surface row in the original stream.
    pub(crate) offset: usize,
    /// Byte offset of the first parameter-body byte in the original stream.
    pub(crate) body_offset: usize,
}

/// Decoded carrier or the declared kind of an unresolved parameter body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceParameterCarrier {
    Unresolved(SurfaceKind),
    WithheldConeOrigin { suffix_start: usize },
    RotationCylinderRefused,
    Resolved(InlineSurfaceCarrier),
    ResolvedFillet(Box<fillet::FilletSurfaceCarrier>),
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

    fn saturate(&mut self, count: usize, capacity: usize) {
        if count >= capacity {
            *self = Self::Withheld;
        }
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

/// The complete surface array bounds and named prototype records of one
/// payload, each read once, at the first spline row that needs it.
#[derive(Default)]
pub(crate) struct SplineReplayPrototypes {
    complete_bounds: Option<Vec<(usize, usize)>>,
    records: Option<Vec<SurfacePrototypeRecord>>,
}

fn associated_spline_replay_prototype<'p>(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    row: &SurfaceRow,
    replays: &'p mut SplineReplayPrototypes,
) -> Result<Option<&'p SurfacePrototypeRecord>, CodecError> {
    if row.kind != SurfaceKind::Spline {
        return Ok(None);
    }
    let complete_bounds = replays
        .complete_bounds
        .get_or_insert_with(|| complete_surface_array_bounds(payload));
    let mut bounds = complete_bounds
        .iter()
        .filter(|(start, end)| row.offset >= *start && row.offset < *end);
    let Some(&(frame_start, frame_end)) = bounds.next() else {
        return Ok(None);
    };
    if bounds.next().is_some() {
        return Ok(None);
    }

    // This route re-reads the same payload to locate a span. The prototype
    // reader in `container` owns the refusal report for these records, so the
    // sink here is a local buffer and states nothing twice.
    let records = match &mut replays.records {
        Some(records) => records,
        records => records.insert(named_prototype_records(
            ctx,
            payload,
            &mut crate::lane_refusal::LaneRefusals::new(),
        )?),
    };
    let records: &'p [SurfacePrototypeRecord] = records;
    Ok((move || {
        let mut prototypes = records.iter().filter(|prototype| {
            matches!(prototype.family, SurfacePrototypeFamily::Spline(_))
                && prototype.offset >= frame_start
                && prototype.offset < frame_end
        });
        let prototype = prototypes.next()?;
        prototypes.next().is_none().then_some(())?;
        (row.offset > prototype.offset).then_some(())?;

        let frame_rows = || {
            rows.iter()
                .filter(|candidate| candidate.offset >= frame_start && candidate.offset < frame_end)
        };
        let previous = frame_rows()
            .filter(|candidate| candidate.offset < prototype.offset)
            .max_by_key(|candidate| candidate.offset);
        let first = if previous.is_some_and(|candidate| candidate.kind == SurfaceKind::Spline) {
            previous
        } else {
            frame_rows()
                .filter(|candidate| {
                    candidate.offset > prototype.offset && candidate.kind == SurfaceKind::Spline
                })
                .min_by_key(|candidate| candidate.offset)
        }?;
        (first.feature_id == row.feature_id && first.offset != row.offset).then_some(prototype)
    })())
}

/// Return the unique spline prototype that owns a later positional replay.
pub(crate) fn positional_spline_replay_prototype<'p>(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    row: &SurfaceRow,
    replays: &'p mut SplineReplayPrototypes,
) -> Result<Option<&'p SurfacePrototypeRecord>, CodecError> {
    associated_spline_replay_prototype(ctx, payload, rows, row, replays)
}

fn take_spline_scalars(
    body: &[u8],
    cursor: &mut usize,
    count: usize,
    name: &str,
    cache: &scalar::ScalarCache,
) -> Option<Vec<f64>> {
    let remaining = body.len().checked_sub(*cursor)?;
    if count > remaining {
        return None;
    }
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, next) = named_spline_scalar_slot(
            &SurfacePrototypeFamily::Spline(SplineLabel::Spline),
            name,
            body,
            *cursor,
            cache,
        )?;
        let value = value?;
        if next <= *cursor {
            return None;
        }
        values.push(value);
        *cursor = next;
    }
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

fn take_spline_vectors(
    body: &[u8],
    cursor: &mut usize,
    count: usize,
    name: &str,
    cache: &scalar::ScalarCache,
) -> Option<Vec<[f64; 3]>> {
    let scalars = take_spline_scalars(body, cursor, count, name, cache)?;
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
    let Some(mut cursor) = envelope_close.checked_add(1) else {
        return Ok(None);
    };

    let mut replay_tangent_conditions = [0; 2];
    for condition in &mut replay_tangent_conditions {
        let (value, next) = compact_int(body, cursor);
        if next <= cursor {
            return Ok(None);
        }
        *condition = value;
        cursor = next;
    }
    if replay_tangent_conditions != shape.tangent_conditions {
        return Ok(None);
    }

    let Some(point_count) = shape.point_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(points) = take_spline_vectors(body, &mut cursor, point_count, "i_points", cache)
    else {
        return Ok(None);
    };
    let Some(u_count) = shape.u_derivative_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(u_derivatives) =
        take_spline_vectors(body, &mut cursor, u_count, "end_u_tangts", cache)
    else {
        return Ok(None);
    };
    let Some(v_count) = shape.v_derivative_count.checked_mul(3) else {
        return Ok(None);
    };
    let Some(v_derivatives) =
        take_spline_vectors(body, &mut cursor, v_count, "end_v_tangts", cache)
    else {
        return Ok(None);
    };
    let Some(mixed_derivatives) = take_spline_vectors(body, &mut cursor, 12, "end_uv_deriv", cache)
    else {
        return Ok(None);
    };
    let Some(u_parameters) =
        take_spline_scalars(body, &mut cursor, shape.u_count, "u_params", cache)
    else {
        return Ok(None);
    };
    let Some(v_parameters) =
        take_spline_scalars(body, &mut cursor, shape.v_count, "v_params", cache)
    else {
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

/// Return the final structural close of a complete positional spline replay
/// of `prototype`.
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

/// Decode a positional spline replay body after its final close was removed.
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

/// One complete contour-chain entry following a positional `srf_array` row's
/// envelope and local-system bodies.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceContourRecord {
    /// Owning `srf_array` geometry identifier.
    pub(crate) surface_id: u32,
    /// Zero-based position in the owning contour chain.
    pub(crate) chain_index: usize,
    /// Two-byte compact reference carried by the contour header.
    pub(crate) curve_header_id: u32,
    /// Stored contour traversal byte.
    pub(crate) trv: u8,
    /// Four ordered parameter-space envelope slots. `None` retains a
    /// structurally framed unresolved slot.
    pub(crate) parameter_envelope: [Option<f64>; 4],
    /// Optional canonical reference following this contour's close marker.
    pub(crate) separator_reference: Option<u32>,
    /// Exact contour bytes from `curve_header_id` through its `e3` or `e1`
    /// close marker.
    pub(crate) body: Vec<u8>,
    /// Byte offset of the contour header in the containing stream.
    pub(crate) offset: usize,
    /// Byte offset of the first parameter-space envelope scalar.
    pub(crate) envelope_offset: usize,
    /// Byte offset of the owning positional surface row.
    pub(crate) surface_row_offset: usize,
}

/// Return the positional parameter record for `surface_id` only when exactly
/// one exists.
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

/// Six-slot model-space envelope frame following a tabulated-cylinder marker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TabulatedCylinderFrame {
    values: cadmpeg_ir::units::FiniteVector<6>,
    prefixes: [u8; 6],
}

impl TabulatedCylinderFrame {
    /// Admits six finite frame coordinates with their scalar prefixes.
    pub(crate) fn new(values: [f64; 6], prefixes: [u8; 6]) -> Option<Self> {
        Some(Self {
            values: cadmpeg_ir::units::FiniteVector::new(values)?,
            prefixes,
        })
    }

    /// Ordered frame coordinates.
    pub(crate) fn values(&self) -> cadmpeg_ir::units::FiniteVector<6> {
        self.values
    }

    /// Scalar-lane prefix bytes in coordinate order.
    pub(crate) fn prefixes(&self) -> [u8; 6] {
        self.prefixes
    }
}

/// Model-space origin with an orthonormal direction pair.
///
/// The positional and legacy analytic carriers hold one of these and add their own scalars.
/// The origin is the origin of a plane, a point on the axis of a cylinder, the apex of a cone
/// and the center of a torus or sphere. The pair is the IR [`OrthonormalFrame3`] and is
/// admitted by its measurement, so an analytic carrier takes the held origin and frame
/// without a second admission.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalFrame {
    origin: FinitePoint3,
    frame: OrthonormalFrame3,
}

impl PositionalFrame {
    /// Admits a finite origin and a unit-length orthogonal direction pair.
    pub(crate) fn new(origin: [f64; 3], axis: [f64; 3], ref_direction: [f64; 3]) -> Option<Self> {
        Some(Self {
            origin: FinitePoint3::new(Point3::from(origin))?,
            frame: OrthonormalFrame3::new(Vector3::from(axis), Vector3::from(ref_direction))?,
        })
    }

    /// Returns the same frame with the axis directed the opposite way.
    pub(crate) fn with_reversed_axis(self) -> Self {
        let mut frame = self.frame;
        frame.reverse_axis();
        Self { frame, ..self }
    }

    /// Returns the origin.
    pub(crate) fn origin(&self) -> [f64; 3] {
        let origin = self.origin.get();
        [origin.x, origin.y, origin.z]
    }
    /// Returns the axis.
    pub(crate) fn axis(&self) -> [f64; 3] {
        (*self.frame.axis().as_raw()).into()
    }
    /// Returns the ref direction.
    pub(crate) fn ref_direction(&self) -> [f64; 3] {
        (*self.frame.reference().as_raw()).into()
    }

    /// Returns the admitted origin.
    pub(crate) fn finite_origin(&self) -> FinitePoint3 {
        self.origin
    }
    /// Returns the admitted direction pair, the axis first.
    pub(crate) fn orthonormal_frame(&self) -> OrthonormalFrame3 {
        self.frame
    }
}

/// Complete model-space carrier and optional axial extent from a positional cylinder row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalCylinderFrame {
    parameter_bounds: Option<[[f64; 2]; 2]>,
    frame: PositionalFrame,
    /// Cylinder radius.
    radius: PositiveLength,
    /// Distance between the axial ends.
    ///
    /// The type carries the sign and the finiteness of a present extent, so a reader converting
    /// one to an IR length runs a total conversion and states no refusal arm.
    ///
    /// `None` states a file condition and not a decode gap: the body either carries no axial
    /// extent field, or carries an axial span that its own nonzero tolerance refuses. A reader
    /// that needs an extent takes one from the surrounding feature or states no geometry.
    length: Option<PositiveLength>,
}

impl PositionalCylinderFrame {
    /// Admits a finite frame with valid directions and dimensions.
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
    /// Admits a finite frame with valid directions around an admitted radius and extent.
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
        })
    }
    /// Returns the frame.
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    pub(crate) fn parameter_bounds(&self) -> Option<[[f64; 2]; 2]> {
        self.parameter_bounds
    }
    /// Returns the radius.
    pub(crate) fn radius(&self) -> PositiveLength {
        self.radius
    }
    /// Returns the length.
    pub(crate) fn length(&self) -> Option<PositiveLength> {
        self.length
    }

    /// The model box of the patch with these angular and axial bounds: for each
    /// axis, its least and its greatest coordinate.
    fn patch_box(&self, [angular, axial]: [[f64; 2]; 2]) -> [[f64; 2]; 3] {
        let origin = self.frame.origin();
        let axis = self.frame.axis();
        let u = self.frame.ref_direction();
        let v = <[f64; 3]>::from(Vector3::from(axis).cross(Vector3::from(u)));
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
}

/// The angles from `bounds[0]` to `bounds[1]` where `u cos + v sin` can be least
/// or greatest: both ends, and the turning angles between them.
fn arc_extreme_angles(u: f64, v: f64, bounds: [f64; 2]) -> impl Iterator<Item = f64> {
    let lower = bounds[0].rem_euclid(std::f64::consts::TAU);
    let upper = lower + bounds[1] - bounds[0];
    let extreme = v.atan2(u);
    let turning = [extreme, extreme + std::f64::consts::PI]
        .map(|angle| lower + (angle - lower).rem_euclid(std::f64::consts::TAU))
        .into_iter()
        .filter(move |angle| *angle <= upper + EPS_INLINE_WITNESS);
    [lower, upper].into_iter().chain(turning)
}

/// Complete model-space carrier decoded from a positional cone row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalConeFrame {
    frame: PositionalFrame,
    half_angle: ApexConeHalfAngle,
}

impl PositionalConeFrame {
    /// Admits a finite apex and valid directions around an admitted half angle.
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
    /// Returns the frame, whose origin is the apex.
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    /// Returns the half angle.
    pub(crate) fn half_angle(&self) -> ApexConeHalfAngle {
        self.half_angle
    }
}

/// Complete model-space carrier decoded from a positional torus row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalTorusFrame {
    frame: PositionalFrame,
    /// Major radius; zero selects the sphere form.
    major_radius: NonNegativeLength,
    /// Minor radius.
    minor_radius: PositiveLength,
}

impl PositionalTorusFrame {
    /// Admits a finite frame with valid directions and dimensions.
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
    /// Returns the frame, whose origin is the center.
    pub(crate) fn frame(&self) -> &PositionalFrame {
        &self.frame
    }
    /// Returns the major radius.
    pub(crate) fn major_radius(&self) -> NonNegativeLength {
        self.major_radius
    }
    /// Returns the minor radius.
    pub(crate) fn minor_radius(&self) -> PositiveLength {
        self.minor_radius
    }
}

/// One circular `arc_z` rail decoded from a positional `ruled_srf` (`0x2a`) row
/// and placed in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalRuledArcZRail {
    pub(crate) center: FinitePoint3,
    pub(crate) axis: UnitVector3,
    pub(crate) ref_direction: UnitVector3,
    pub(crate) radius: PositiveLength,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
}

/// Complete model-space carrier decoded from a positional `0x2a` `ruled_srf` row
/// whose two rails are `arc_z` curves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionalRuledArcZFrame {
    pub(crate) height: f64,
    pub(crate) first: PositionalRuledArcZRail,
    pub(crate) second: PositionalRuledArcZRail,
}

/// Six finite outline coordinates in a positional torus-or-sphere body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TorusOutlineFrame {
    /// Ordered outline coordinates.
    pub(crate) values: [f64; 6],
    /// Compact selector following the outline marker.
    pub(crate) selector: u32,
    /// Byte offset of the outline marker relative to the parameter body.
    pub(crate) offset: usize,
}

/// Five finite endpoint coordinates in an untagged type-26 body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type26FiveCoordinateEnvelope {
    /// Final five coordinates after the leading body-local scalar.
    pub(crate) values: [f64; 5],
    /// Byte offset of the first retained coordinate relative to the body.
    pub(crate) offset: usize,
}

/// Four finite coordinates separated by a body-local control payload in a type-26 body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type26SplitCoordinateEnvelope {
    /// Two coordinates before and two coordinates after the control payload.
    pub(crate) values: [f64; 4],
    /// Byte offset of the first coordinate relative to the body.
    pub(crate) offset: usize,
}

/// Finite nonnegative major and positive minor radius overrides in a positional
/// torus-or-sphere body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TorusRadiusOverrides {
    /// Major torus radius, or zero for a sphere.
    pub(crate) radius1: f64,
    /// Minor torus radius, or sphere radius.
    pub(crate) radius2: f64,
    /// Whether the first stored scalar is `radius2` or `radius1 + radius2`.
    pub(crate) radius2_encoding: TorusRadius2Encoding,
    /// Byte offset of the `18 0d` radius trailer marker.
    pub(crate) offset: usize,
}

/// Interpretation of the first radial scalar in a tagged type-26 trailer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TorusRadius2Encoding {
    /// The scalar stores `radius2` directly.
    Direct,
    /// The scalar stores the outer ring radius `radius1 + radius2`.
    OuterRingDifference,
}

/// Terminal half-angle override in a positional cone body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConeHalfAngleOverride {
    /// Cone half angle.
    pub(crate) radians: ApexConeHalfAngle,
    /// Byte offset of the positive-DICT token relative to the parameter body.
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy)]
struct ConeHalfAngleLayout {
    value: ApexConeHalfAngle,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy)]
struct SupportApexConeOperand {
    frame: PositionalConeFrame,
    start: usize,
    reference_start: usize,
    reference_end: usize,
    angle: ConeHalfAngleLayout,
}

impl SupportApexConeOperand {
    fn scalar_end_at(self, offset: usize) -> Option<usize> {
        if (self.start..self.reference_start).contains(&offset) {
            Some(self.reference_start)
        } else if (self.reference_start..self.reference_end).contains(&offset) {
            Some(self.reference_end)
        } else if (self.reference_end..self.angle.start).contains(&offset) {
            Some(self.angle.start)
        } else if (self.angle.start..self.angle.end).contains(&offset) {
            Some(self.angle.end)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct TorusRadiusOverrideLayout {
    overrides: TorusRadiusOverrides,
    radius2_start: usize,
    radius2_end: usize,
    radius1_start: usize,
}

/// Diameter and model-space extent endpoints from a bounded type-24 round body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type24RoundEnvelope {
    /// Positive difference between the two stored diameter endpoints.
    pub(crate) diameter: f64,
    /// Opposite model-space extent corners.
    pub(crate) extent_endpoints: [[f64; 3]; 2],
}

/// Finite axial parameters and model-space endpoint samples from a generated
/// type-24 round edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Type24RoundEdgeEnvelope {
    /// The two stored edge parameters in source order.
    pub(crate) parameter_interval: [f64; 2],
    /// The two model-space edge endpoints in source order.
    pub(crate) vertices: [[f64; 3]; 2],
    /// Optional generated-entity reference following the endpoint samples.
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
    let mut pairs = (0..3)
        .flat_map(|first| ((first + 1)..3).map(move |second| (first, second)))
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

/// One maximal unframed span inside a positional surface parameter body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterOpaqueSpan {
    /// Exact source bytes in the span.
    pub(crate) raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    /// Byte offset relative to the start of the parameter body.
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

/// One scalar token located within a positional surface parameter body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceParameterScalar {
    /// Raw decoded scalar value, which can be nonfinite, or `None` for a
    /// structurally framed token whose numeric mapping is not defined.
    pub(crate) value: Option<f64>,
    /// Exact source bytes occupied by the token.
    pub(crate) raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    /// Byte offset relative to the start of the parameter body.
    pub(crate) offset: usize,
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

/// Complete finite positional construction for a line-generated extrusion
/// surface, with nonparallel sweep and directrix directions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineExtrusionFrame {
    /// Stored model-space sweep direction.
    pub(crate) direction: [f64; 3],
    /// Two model-space points defining the straight directrix.
    pub(crate) directrix: [[f64; 3]; 2],
}

impl LineExtrusionFrame {
    fn is_valid(&self) -> bool {
        let normalize = |vector: [f64; 3]| {
            if !vector.into_iter().all(f64::is_finite) {
                return None;
            }
            let magnitude = vector[0].hypot(vector[1]).hypot(vector[2]);
            (magnitude.is_finite() && magnitude > 0.0)
                .then(|| vector.map(|value| value / magnitude))
        };
        let directrix =
            std::array::from_fn(|axis| self.directrix[1][axis] - self.directrix[0][axis]);
        let Some(direction) = normalize(self.direction) else {
            return false;
        };
        let Some(directrix) = normalize(directrix) else {
            return false;
        };
        let normal = [
            directrix[1] * direction[2] - directrix[2] * direction[1],
            directrix[2] * direction[0] - directrix[0] * direction[2],
            directrix[0] * direction[1] - directrix[1] * direction[0],
        ];
        normal.into_iter().any(|value| value != 0.0)
    }
}

/// One positional cubic B-spline replay bound to a following tabulated-
/// cylinder surface row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabulatedCylinderCurveReplay {
    /// Exact bytes from the replay curve identifier through the terminal
    /// `f6 e3` trailer.
    pub(crate) body: Vec<u8>,
    /// Owning `geom_type = 2c` surface identifier.
    pub(crate) surface_id: u32,
    /// Replayed curve identifier.
    pub(crate) curve_id: u32,
    /// Raw curve-family discriminator.
    pub(crate) curve_type: u8,
    /// Stored curve flip byte.
    pub(crate) flip: u8,
    /// Stored tangent-condition byte.
    pub(crate) tangent_condition: u8,
    /// B-spline degree.
    pub(crate) degree: u8,
    /// Exact parameter body bytes.
    pub(crate) parameter_body: Vec<u8>,
    /// Four contiguous control-point entity identifiers.
    pub(crate) control_point_ids: [u32; 4],
    /// Reference following the control-point-array header.
    pub(crate) successor_reference: u32,
    /// Four individually bounded packed control-point bodies.
    pub(crate) control_point_bodies: [cadmpeg_ir::native::bytes::NativeBytes; 4],
    /// Two-coordinate control points when both scalar tokens consume their
    /// complete packed bodies.
    pub(crate) control_points: [Option<[f64; 2]>; 4],
    /// Reference in the terminal control-point trailer.
    pub(crate) terminal_reference: u32,
    /// Byte offset of the replay curve identifier.
    pub(crate) offset: usize,
    /// Byte offset of the owning surface row.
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
        self.scalar_tokens.retain(|token| {
            token
                .offset
                .checked_add(token.raw.len())
                .is_some_and(|end| end <= suffix.start)
        });
        self.scalar_frames = scalar_frames(&self.scalar_tokens);
        self.opaque_spans = opaque_spans(&self.body, &self.scalar_tokens);
        Ok(true)
    }

    /// Declared surface family, retained even when no carrier is decoded.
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
                InlineSurfaceCarrier::RuledArcZ(_) => {
                    SurfaceKind::Extrusion(ExtrusionVariant::Linear)
                }
            },
            SurfaceParameterCarrier::ResolvedFillet(_) => SurfaceKind::Fillet,
        }
    }

    /// Context-independent scalar values in body order.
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

    /// Returns the decoded positional `ruled_srf` `arc_z` rail pair when present.
    pub(crate) fn ruled_arc_z_frame(&self) -> Option<PositionalRuledArcZFrame> {
        match &self.carrier {
            SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::RuledArcZ(frame)) => {
                Some(*frame)
            }
            _ => None,
        }
    }

    /// Whether the bounded body has the inline non-plane envelope delimiter.
    ///
    /// The terminal local-system close is excluded from `body`; the single
    /// remaining compound close therefore identifies the envelope close.
    pub(crate) fn has_inline_non_plane_envelope(&self) -> bool {
        let Some(envelope_close) = self
            .body
            .iter()
            .position(|byte| *byte == psb::token::COMPOUND_CLOSE)
        else {
            return false;
        };
        self.body.iter().fold(0usize, |count, byte| {
            count + usize::from(*byte == psb::token::COMPOUND_CLOSE)
        }) == 1
            && self.body[..envelope_close].contains(&0x12)
            && self.body.len() > envelope_close + 1
    }

    /// Whether the bounded body ends with a complete inline non-plane local
    /// system and its family suffix.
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
        let local_starts =
            std::iter::once(0).chain(self.body.iter().enumerate().filter_map(|(offset, byte)| {
                (*byte == psb::token::COMPOUND_CLOSE).then_some(offset + 1)
            }));
        for local in local_starts.filter_map(|local_start| self.body.get(local_start..)) {
            for prefix in scalar::decode_inline_non_plane_local_system_prefix(ctx, local, &cache)? {
                for frame in inline_resolved_frames(ctx, local, prefix, &cache)? {
                    if decode_inline_surface_suffix_at(kind, local, frame.cursor, &cache)
                        .is_some_and(|(_, end)| end == local.len())
                    {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Decode the terminal positive-DICT half-angle of a positional cone body.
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

    /// Decode the tagged radius trailer of a positional torus-or-sphere body.
    #[must_use]
    pub(crate) fn torus_radius_overrides(&self) -> Option<TorusRadiusOverrides> {
        let kind = self.kind();
        if kind != SurfaceKind::TorusOrSphere {
            return None;
        }
        torus_radius_override_layout(&self.body).map(|layout| layout.overrides)
    }

    /// Decode a type-26 row's terminal replay of its section prototype's
    /// minor radius.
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
        (slot.offset.checked_add(slot.raw.len()) == Some(self.body.len())
            && value.to_bits() == prototype_minor_radius.to_bits())
        .then_some(value)
    }

    /// Decode the terminal outline frame of a positional torus-or-sphere body.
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
            cursor = cursor.checked_add(slot.raw.len())?;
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

    /// Decode the bounded untagged five-coordinate type-26 envelope.
    #[must_use]
    pub(crate) fn type26_five_coordinate_envelope(&self) -> Option<Type26FiveCoordinateEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::TorusOrSphere).then_some(())?;
        if self.body.ends_with(&[0xf7, 0x1c]) {
            let frame_end = self.body.len().checked_sub(2)?;
            if let Some(frame) = self.scalar_frames.last() {
                let end = frame
                    .slots
                    .last()
                    .and_then(|slot| slot.offset.checked_add(slot.raw.len()));
                if let (
                    Ok([coordinate0, coordinate1, coordinate2, coordinate3, coordinate4]),
                    true,
                ) = (
                    <&[SurfaceParameterScalar; 5]>::try_from(frame.slots.as_slice()),
                    end == Some(frame_end),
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
                let first_end = first
                    .slots
                    .last()
                    .and_then(|slot| slot.offset.checked_add(slot.raw.len()))?;
                let second_end = second
                    .slots
                    .last()
                    .and_then(|slot| slot.offset.checked_add(slot.raw.len()))?;
                if let (
                    Some([coordinate0, coordinate1, coordinate2]),
                    Ok([coordinate3, coordinate4]),
                    true,
                ) = (
                    first.slots.last_chunk::<3>(),
                    <&[SurfaceParameterScalar; 2]>::try_from(second.slots.as_slice()),
                    first_end < second.offset && second_end == frame_end,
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
        let (frame_offset, leading_count, frame_end) =
            if self.body.starts_with(&[0x18, 0x18, 0x01, 0x11]) && self.body.ends_with(&[0x18]) {
                (4, 1, self.body.len() - 1)
            } else if self.body.get(8..19)
                == Some(&[
                    0x18, 0x94, 0x3f, 0x02, 0x70, 0x16, 0xbe, 0xfc, 0x00, 0x12, 0x20,
                ])
                && self.body.get(44) == Some(&0x21)
            {
                (19, 0, 44)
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
        let mut cursor = frame.offset;
        for slot in &frame.slots {
            (slot.offset == cursor).then_some(())?;
            cursor = cursor.checked_add(slot.raw.len())?;
        }
        (cursor == frame_end).then_some(())?;
        let values = [a1.value?, a2.value?, b0.value?, b1.value?, b2.value?];
        values
            .iter()
            .all(|value| value.is_finite())
            .then_some(Type26FiveCoordinateEnvelope {
                values,
                offset: a1.offset,
            })
    }

    /// Decode the type-26 envelope whose final coordinate pair follows a
    /// six-byte body-local control payload.
    #[must_use]
    pub(crate) fn type26_split_coordinate_envelope(&self) -> Option<Type26SplitCoordinateEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::TorusOrSphere
            && self.body.get(8..19)
                == Some(&[
                    0x18, 0x94, 0x3f, 0x02, 0x70, 0x16, 0xbe, 0xfc, 0x00, 0x12, 0x20,
                ])
            && self.body.get(30) == Some(&0x3a)
            && self.body.len() == 48)
            .then_some(())?;
        let decode_at = |offset| {
            let (value, end) = scalar::decode(&self.body, offset)?;
            value.is_finite().then_some((value, end))
        };
        let (a1, first_end) = decode_at(19)?;
        let (a2, second_end) = decode_at(first_end)?;
        (second_end == 30).then_some(())?;
        let (b1, third_end) = decode_at(37)?;
        let (b2, fourth_end) = decode_at(third_end)?;
        (third_end == 45 && fourth_end == self.body.len()).then_some(())?;
        Some(Type26SplitCoordinateEnvelope {
            values: [a1, a2, b1, b2],
            offset: 19,
        })
    }

    /// Decode the rolling radius repeated by a bounded type-24 round envelope.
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

    /// Decode a type-24 radius in a class-913 generated-round context.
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
        (terminal.offset.checked_add(terminal.raw.len())? == terminal_end).then_some(())?;
        (terminal.raw.len() == 7
            && terminal
                .raw
                .first()
                .is_some_and(|prefix| matches!(prefix, 0x53..=0xa3)))
        .then_some(())?;
        let radius = terminal.value?;
        (radius.is_finite() && radius > 0.0).then_some(radius)
    }

    /// Decode the diameter and extent envelope of a scalar-frame type-24 row.
    #[must_use]
    pub(crate) fn type24_scalar_frame_round_envelope(&self) -> Option<Type24RoundEnvelope> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder).then_some(())?;
        self.type24_scalar_frame_round_layout()
    }

    /// Decode the final two three-coordinate corners of a type-24 patch.
    #[must_use]
    pub(crate) fn type24_terminal_corner_envelope(&self) -> Option<[[f64; 3]; 2]> {
        let kind = self.kind();
        (kind == SurfaceKind::Cylinder && self.boundary == SurfaceBodyBoundary::CompoundClose)
            .then_some(())?;
        let terminal = self.scalar_frames.last()?;
        if self.terminal_scalar_frame_has_owned_end(terminal).is_none() {
            let terminal_end = terminal
                .slots
                .iter()
                .try_fold(terminal.offset, |cursor, slot| {
                    (slot.offset == cursor).then(|| cursor + slot.raw.len())
                })?;
            (self.body.get(terminal_end..) == Some(&[0xf7, 0x17][..])).then_some(())?;
        }
        let corners = terminal.slots.get(terminal.slots.len().checked_sub(6)?..)?;
        let values = six_finite_scalar_values(corners)?;
        Some([*values.first_chunk::<3>()?, *values.last_chunk::<3>()?])
    }

    /// Decode a source-bound selector-corner interval cylinder.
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

    /// Decode every cylinder placement allowed by a type-24 axial-interval
    /// corner envelope whose control shell does not select a radial quadrant.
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

    /// Decode the positional round-edge envelope carried by a type-24 row.
    ///
    /// The leading control shell and the separator are structural. They must
    /// be consumed before the first-coordinate scalar lane is entered; a
    /// generic scalar walk would mistake separator payload bytes for vertex
    /// coordinates. A compound close may follow the optional generated-entity
    /// reference when the row continues with another bounded body.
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
        let generated_entity_reference = if self.body.get(cursor) == Some(&psb::token::ENTITY_REF) {
            let (reference, end) = psb::reference_id(&self.body, cursor + 1).ok()?;
            cursor = end;
            Some(reference)
        } else {
            None
        };
        let valid_end =
            cursor == self.body.len() || self.body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE);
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

    /// The maximal scalar-token frame ending at the body boundary.
    #[must_use]
    pub(crate) fn terminal_scalar_frame(&self) -> Option<&SurfaceParameterScalarFrame> {
        terminal_scalar_frame_of(&self.body, &self.scalar_frames)
    }

    fn terminal_scalar_frame_has_owned_end(
        &self,
        terminal: &SurfaceParameterScalarFrame,
    ) -> Option<()> {
        let terminal_end = terminal
            .slots
            .iter()
            .try_fold(terminal.offset, |cursor, slot| {
                (slot.offset == cursor).then(|| cursor + slot.raw.len())
            })?;
        if terminal_end == self.body.len() {
            return Some(());
        }
        let suffix = self.body.get(terminal_end..)?;
        if matches!(suffix, [0x00 | 0x10 | 0x18]) {
            return Some(());
        }
        (suffix.first() == Some(&psb::token::ENTITY_REF)).then_some(())?;
        let (_, reference_end) = psb::reference_id(&self.body, terminal_end + 1).ok()?;
        (reference_end == self.body.len()).then_some(())
    }

    fn type24_single_diameter_round_frame(&self) -> Option<PositionalCylinderFrame> {
        (self.boundary == SurfaceBodyBoundary::CompoundClose).then_some(())?;
        let terminal = self.scalar_frames.last()?;
        (terminal.slots.len() == 8).then_some(())?;
        self.terminal_scalar_frame_has_owned_end(terminal)?;
        let diameter = terminal.slots[1].value?;
        let corners = &terminal.slots[2..];
        let values = six_finite_scalar_values(corners)?;
        let first = *values.first_chunk::<3>()?;
        let second = *values.last_chunk::<3>()?;
        let spans = std::array::from_fn::<_, 3, _>(|axis| second[axis] - first[axis]);
        let scale = values
            .iter()
            .chain([&diameter])
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        (diameter.is_finite() && diameter > EPS_SURFACE_NONZERO * scale).then_some(())?;
        let mut radial_axes = (0..3)
            .filter(|axis| (spans[*axis].abs() - diameter).abs() <= EPS_SURFACE_AGREEMENT * scale);
        let radial_axis = radial_axes.next()?;
        radial_axes.next().is_none().then_some(())?;
        let mut axis_delta = spans;
        axis_delta[radial_axis] = 0.0;
        let length = axis_delta
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        (length > EPS_SURFACE_NONZERO * scale).then_some(())?;
        let mut origin = first;
        origin[radial_axis] = f64::midpoint(first[radial_axis], second[radial_axis]);
        let axis = axis_delta.map(|value| value / length);
        let mut ref_direction = [0.0; 3];
        ref_direction[radial_axis] = spans[radial_axis].signum();
        PositionalCylinderFrame::new(origin, axis, ref_direction, 0.5 * diameter, Some(length))
    }

    fn type24_square_radial_round_frame(&self) -> Option<PositionalCylinderFrame> {
        (self.boundary == SurfaceBodyBoundary::CompoundClose).then_some(())?;
        let terminal = self.scalar_frames.last()?;
        ((6..=9).contains(&terminal.slots.len())).then_some(())?;
        let repeated_diameter_shell = if terminal.slots.len() == 7 {
            if let [leading, _] = self.scalar_frames.as_slice() {
                let leading_end = leading
                    .slots
                    .iter()
                    .try_fold(leading.offset, |cursor, slot| {
                        (slot.offset == cursor).then(|| cursor + slot.raw.len())
                    })?;
                let control_length = terminal.offset.checked_sub(leading_end)?;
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
        let corners = &terminal.slots[terminal.slots.len() - 6..];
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
        let axis_index = 3usize.checked_sub(first_radial + second_radial)?;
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
        let spans = std::array::from_fn::<_, 3, _>(|index| {
            layout.extent_endpoints[1][index] - layout.extent_endpoints[0][index]
        });
        let scale = layout
            .extent_endpoints
            .iter()
            .flatten()
            .chain([layout.diameter].iter())
            .map(|value| value.abs())
            .fold(1.0, f64::max);
        let mut radial_indices = spans.iter().enumerate().filter_map(|(index, span)| {
            ((span.abs() - layout.diameter).abs() <= EPS_SURFACE_AGREEMENT * scale).then_some(index)
        });
        let radial_index = radial_indices.next()?;
        radial_indices.next().is_none().then_some(())?;
        let mut axis_vector = spans;
        axis_vector[radial_index] = 0.0;
        let length = axis_vector
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        (length.is_finite() && length > EPS_SURFACE_NONZERO * scale).then_some(())?;
        let mut origin = layout.extent_endpoints[0];
        origin[radial_index] = f64::midpoint(
            layout.extent_endpoints[0][radial_index],
            layout.extent_endpoints[1][radial_index],
        );
        let mut ref_direction = [0.0; 3];
        ref_direction[radial_index] = spans[radial_index].signum();
        PositionalCylinderFrame::new(
            origin,
            axis_vector.map(|value| value / length),
            ref_direction,
            0.5 * layout.diameter,
            Some(length),
        )
    }

    fn type24_held_coordinate_round_frame(&self) -> Option<PositionalCylinderFrame> {
        let contiguous_end = |frame: &SurfaceParameterScalarFrame| {
            frame.slots.iter().try_fold(frame.offset, |cursor, slot| {
                (slot.offset == cursor).then(|| cursor + slot.raw.len())
            })
        };
        let [leading, controls, terminal] = self.scalar_frames.as_slice() else {
            return None;
        };
        let [leading_zero, _] = leading.slots.as_slice() else {
            return None;
        };
        (leading.offset == 0
            && leading_zero.value == Some(0.0)
            && contiguous_end(leading) == Some(9)
            && self.body.get(9..11) == Some(&[0x78, 0xac])
            && controls.offset == 11)
            .then_some(())?;
        let values = match (controls.slots.as_slice(), terminal.slots.as_slice()) {
            ([_, _], [axial_start, radial_start, held, axial_end, radial_end]) => {
                (contiguous_end(controls) == Some(25)
                    && self.body.get(25..27) == Some(&[0x24, 0x00])
                    && terminal.offset == 27
                    && contiguous_end(terminal) == Some(self.body.len()))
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
                let controls_end = contiguous_end(controls)?;
                let terminal_end = contiguous_end(terminal)?;
                (control.value?.is_finite()
                    && controls_end.checked_add(2) == Some(terminal.offset)
                    && auxiliary.value?.is_finite()
                    && (terminal_end == self.body.len()
                        || self.body.get(terminal_end..) == Some(&[0xf7, 0x18])))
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
        let contiguous_end = |frame: &SurfaceParameterScalarFrame| {
            frame.slots.iter().try_fold(frame.offset, |cursor, slot| {
                (slot.offset == cursor).then(|| cursor + slot.raw.len())
            })
        };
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
        let middle_end = contiguous_end(middle)?;
        (leading.offset == 0
            && zero.value == Some(0.0)
            && contiguous_end(leading) == Some(9)
            && self.body.get(9) == Some(&0x12)
            && middle.offset == 10
            && self.body.get(middle_end..terminal.offset) == Some(&[0x34, 0xf0, 0x00])
            && contiguous_end(terminal) == Some(self.body.len()))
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

    /// Read two diameter endpoints, each a `[start, end]` pair, and then
    /// `coordinate_count` extent coordinates that stop at `end`.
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
        let frame_reaches_body_end = |end: usize| {
            if end == self.body.len() {
                return true;
            }
            self.body.get(end) == Some(&psb::token::ENTITY_REF)
                && psb::reference_id(&self.body, end + 1)
                    .is_ok_and(|(_, reference_end)| reference_end == self.body.len())
        };
        let contiguous_slots_end = |frame: &SurfaceParameterScalarFrame| {
            let mut cursor = frame.offset;
            for slot in &frame.slots {
                (slot.offset == cursor).then_some(())?;
                cursor = cursor.checked_add(slot.raw.len())?;
                slot.value?.is_finite().then_some(())?;
            }
            Some(cursor)
        };
        let (diameter_endpoints, extent_endpoints) = match self.scalar_frames.as_slice() {
            [frame]
                if matches!(
                    self.body.get(..frame.offset),
                    Some([0x15] | [0x00, 0x15, 0x1c])
                ) =>
            {
                let end = contiguous_slots_end(frame)?;
                let [first, _, second, a0, a1, a2, b0, b1, b2] = frame.slots.as_slice() else {
                    return None;
                };
                frame_reaches_body_end(end).then_some(())?;
                (
                    [first.value?, second.value?],
                    [
                        [a0.value?, a1.value?, a2.value?],
                        [b0.value?, b1.value?, b2.value?],
                    ],
                )
            }
            [leading, trailing] if leading.slots.len() == 1 => {
                let leading_end = contiguous_slots_end(leading)?;
                let [first] = leading.slots.as_slice() else {
                    return None;
                };
                let trailing_end = contiguous_slots_end(trailing)?;
                let [second, a0, a1, a2, b0, b1, b2] = trailing.slots.as_slice() else {
                    return None;
                };
                let controls_match = (leading.offset == 1
                    && matches!(self.body.first(), Some(0x11..=0x14))
                    && trailing.offset == leading_end + 1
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
                (controls_match && frame_reaches_body_end(trailing_end)).then_some(())?;
                (
                    [first.value?, second.value?],
                    [
                        [a0.value?, a1.value?, a2.value?],
                        [b0.value?, b1.value?, b2.value?],
                    ],
                )
            }
            [leading, trailing] => {
                let leading_end = contiguous_slots_end(leading)?;
                let [_, first] = leading.slots.as_slice() else {
                    return None;
                };
                let trailing_end = contiguous_slots_end(trailing)?;
                let [second, a0, a1, a2, b0, b1, b2] = trailing.slots.as_slice() else {
                    return None;
                };
                ((leading.offset == 0
                    || (leading.offset == 1 && matches!(self.body.first(), Some(0x19 | 0x32))))
                    && self.body.get(leading_end..trailing.offset) == Some(&[0x12])
                    && frame_reaches_body_end(trailing_end))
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

    /// Decode the common model-space sweep-direction prefix of a positional
    /// `surface_of_extrusion` body.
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
        let direction_end = direction.offset
            + direction
                .slots
                .iter()
                .map(|slot| slot.raw.len())
                .sum::<usize>();
        let separator = self.opaque_spans.first()?;
        if separator.offset != direction_end || !separator.raw.starts_with(&[0x00, 0x0c, 0x9a]) {
            return None;
        }
        let direction = [x.value?, y.value?, z.value?];
        direction
            .iter()
            .all(|value| value.is_finite())
            .then_some(direction)
    }

    /// Decode the positional body used by an unbound straight
    /// `surface_of_extrusion` instance.
    ///
    /// Generic scalar framing covers the original direction/directrix form.
    /// The specialized tabulated-cylinder frame covers the lane-specific
    /// coordinate form; callers must exclude rows owned by a cubic replay
    /// before using this result.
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
            if first_gap.offset
                != direction.offset
                    + direction
                        .slots
                        .iter()
                        .map(|slot| slot.raw.len())
                        .sum::<usize>()
                || first_gap.raw != [0x00, 0x0c, 0x9a]
                || directrix.offset != first_gap.offset + first_gap.raw.len()
            {
                return None;
            }
            if self.opaque_spans.len() > 2 {
                return None;
            }
            if let Some(reference) = self.opaque_spans.get(1) {
                let directrix_end = directrix.offset
                    + directrix
                        .slots
                        .iter()
                        .map(|slot| slot.raw.len())
                        .sum::<usize>();
                if reference.offset != directrix_end || reference.raw.first() != Some(&0xf7) {
                    return None;
                }
                let (_, end) = psb::reference_id(&reference.raw, 1).ok()?;
                if end != reference.raw.len() {
                    return None;
                }
            }
            return Some(LineExtrusionFrame {
                direction: direction_values,
                directrix: directrix_points,
            })
            .filter(LineExtrusionFrame::is_valid);
        }

        let frame = self.tabulated_cylinder_frame()?;
        let [start_x, start_y, start_z, end_x, end_y, end_z] = frame.values().get();
        Some(LineExtrusionFrame {
            direction: direction_values,
            directrix: [[start_x, start_y, start_z], [end_x, end_y, end_z]],
        })
        .filter(LineExtrusionFrame::is_valid)
    }
}

fn type24_round_edge_shell_end(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    match body {
        [0x1b | 0x34, _, 0x00, ..] => Some(3),
        [0x5a, 0xb2, ..] => Some(2),
        [0x39, 0x19 | 0x29, 0x00, ..] => Some(3),
        [0x18, ..] => Some(1),
        [0xeb..=0xed, 0xba, _, _, _, ..] => Some(5),
        [0x32, _, _, _, _, _, _, _, ..] => Some(8),
        [0x19, ..] => scalar::decode_round_edge_coordinate(body, 1, cache).map(|(_, end)| end),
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
        return (end == offset + 7 && body.get(end) == Some(&0x2d)).then_some(end);
    }
    if matches!(body.get(offset), Some(0x11..=0x14)) {
        return Some(offset + 1);
    }
    if matches!(body.get(offset), Some(0x00 | 0x34)) {
        return body.get(offset + 1..offset + 3).map(|_| offset + 3);
    }
    None
}

/// Structural classification of a plane-row local-system chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalSystemClassification {
    /// Compact byte-characterised local-system form.
    Simple,
    /// Structurally bounded chunk outside the compact form.
    Unclassified,
}

/// Inherited twelve-slot support frame following a plane-row envelope.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaneLocalSystem {
    /// Owning plane surface identifier.
    pub(crate) surface_id: u32,
    /// Exact bytes between the envelope close and local-system close.
    pub(crate) body: Vec<u8>,
    /// Twelve inherited `f9 04 03` scalar slots; unresolved slots remain `None`.
    pub(crate) slots: [Option<f64>; 12],
    /// Decoded support-frame layout, when the scalar carrier is complete.
    pub(crate) layout: Option<scalar::PlaneSupportFrameLayout>,
    /// Compact versus raw-preserved chunk classification.
    pub(crate) classification: LocalSystemClassification,
    /// Byte offset of the plane row in the original stream.
    pub(crate) row_offset: usize,
    /// Byte offset of the local-system chunk in the original stream.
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
                let origin = Some([slots[9], slots[10], slots[11]]);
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

/// Return whether a retained plane frame agrees with the strict matrix form.
///
/// The matrix form carries an explicit zero rank column. Its frame is
/// authoritative over envelope coordinates that merely hold one coordinate
/// equal across two stored corners; treating that bound as a second plane
/// equation would reject valid oblique planes.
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

/// Plane-specific positional envelope layout.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlaneEnvelope {
    /// Four 2D bound values followed by two 3D corner triples.
    Standard {
        /// Two parameter-space bound pairs.
        bounds_2d: [[Option<f64>; 2]; 2],
        /// Two model-space corner triples.
        corners_3d: [[Option<f64>; 3]; 2],
    },
    /// `0x0e` variant with three prefix values and two 3D corner triples.
    Compact {
        /// Three envelope-prefix values.
        prefix: [Option<f64>; 3],
        /// Two model-space corner triples.
        corners_3d: [[Option<f64>; 3]; 2],
    },
}

/// Decoded positional envelope for one plane row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaneEnvelopeRecord {
    /// Owning plane surface identifier.
    pub(crate) surface_id: u32,
    /// Exact envelope bytes, including a compact-variant marker.
    pub(crate) body: Vec<u8>,
    /// Plane-specific envelope layout.
    pub(crate) envelope: PlaneEnvelope,
    /// Per-coordinate equality of the two stored model-space corners. `None`
    /// means equality cannot be decided from the scalar token pair.
    pub(crate) corner_coordinate_equal: [Option<bool>; 3],
    /// Exact token bytes for each declared envelope scalar slot.
    pub(crate) scalar_tokens: Vec<cadmpeg_ir::native::bytes::NativeBytes>,
    /// Byte offset of the plane row in the original stream.
    pub(crate) row_offset: usize,
    /// Byte offset of the envelope body in the original stream.
    pub(crate) offset: usize,
}

/// Axis-aligned model-space plane with one held coordinate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OutlinePlane {
    /// Owning `srf_array` surface identifier.
    pub(crate) surface_id: u32,
    /// Model-space plane origin with only the held coordinate populated.
    pub(crate) origin: [f64; 3],
    /// Unit model-space normal of the held coordinate.
    pub(crate) normal: UnitVector3,
    /// Unit in-plane direction for carrier constructions.
    /// The outline does not define the surface parameter chart.
    pub(crate) u_axis: UnitVector3,
    /// Byte offset of the outline body.
    pub(crate) offset: usize,
}

impl OutlinePlane {
    pub(crate) fn normal(&self) -> [f64; 3] {
        Vector3::from(self.normal).into()
    }

    pub(crate) fn u_axis(&self) -> [f64; 3] {
        Vector3::from(self.u_axis).into()
    }
}

/// Return the outline plane for `surface_id` only when exactly one exists.
pub(crate) fn unique_outline_plane(
    planes: &[OutlinePlane],
    surface_id: u32,
) -> Option<&OutlinePlane> {
    exactly_one(planes.iter().filter(|plane| plane.surface_id == surface_id))
}

/// Derive axis-aligned plane equations from complete, non-degenerate outline
/// corner pairs. Ambiguous pairs with zero or multiple held axes are withheld.
fn outline_planes(envelopes: &[PlaneEnvelopeRecord]) -> Vec<OutlinePlane> {
    let mut result = Vec::new();
    for record in envelopes {
        let corners = match &record.envelope {
            PlaneEnvelope::Standard { corners_3d, .. }
            | PlaneEnvelope::Compact { corners_3d, .. } => corners_3d,
        };
        let mut held = (0..3).filter(|axis| record.corner_coordinate_equal[*axis] == Some(true));
        let Some(axis) = held.next() else {
            continue;
        };
        if held.next().is_some()
            || record
                .corner_coordinate_equal
                .iter()
                .enumerate()
                .any(|(candidate, equal)| candidate != axis && *equal != Some(false))
        {
            continue;
        }
        let Some(coordinate) = corners[0][axis] else {
            continue;
        };
        let mut origin = [0.0; 3];
        origin[axis] = coordinate;
        let normal = [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
        ][axis];
        let u_axis = if axis == 0 {
            UnitVector3::Y_AXIS
        } else {
            UnitVector3::X_AXIS
        };
        result.push(OutlinePlane {
            surface_id: record.surface_id,
            origin,
            normal,
            u_axis,
            offset: record.offset,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result
}

/// Derive axis-aligned plane equations from complete positional corner frames
/// owned by uniquely identified plane rows.
pub(crate) fn positional_frame_planes(
    parameters: &[SurfaceParameterRecord],
    rows: &[SurfaceRow],
) -> Vec<OutlinePlane> {
    let mut result = Vec::new();
    for record in parameters {
        if record.boundary != SurfaceBodyBoundary::CompoundClose
            || unique_surface_parameter(parameters, record.surface_id) != Some(record)
            || unique_surface_row(rows, record.surface_id)
                .is_none_or(|row| row.kind != SurfaceKind::Plane)
        {
            continue;
        }
        let marked_frames = record.scalar_frames.iter().filter_map(|frame| {
            (frame.slots.len() == 6
                && frame.offset >= 3
                && record.body.get(frame.offset - 3..frame.offset) == Some(&[0x00, 0x0c, 0x9a]))
            .then_some((frame.offset, frame.slots.as_slice()))
        });
        let auxiliary_frame = (|| {
            let [leading, terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            let [leading_slot] = leading.slots.as_slice() else {
                return None;
            };
            let [_, corners @ ..] = terminal.slots.as_slice() else {
                return None;
            };
            let leading_end = leading_slot.offset.checked_add(leading_slot.raw.len())?;
            let terminal_end = terminal
                .slots
                .iter()
                .try_fold(terminal.offset, |cursor, slot| {
                    (slot.offset == cursor).then(|| cursor + slot.raw.len())
                })?;
            (leading.offset == 3
                && leading_end == 10
                && terminal.offset == 18
                && corners.len() == 6
                && terminal_end == record.body.len()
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
                (7..=10).contains(&frame.slots.len())
                    && frame.slots.last().is_some_and(|slot| {
                        slot.offset.checked_add(slot.raw.len()) == Some(frame_end)
                    })
            });
            let terminal = frames.next()?;
            frames.next().is_none().then_some(())?;
            record.body.ends_with(&[0xf7, 0x0c]).then_some(())?;
            let corners = &terminal.slots[terminal.slots.len() - 6..];
            Some((corners[0].offset, corners))
        })();
        let terminal_corner_frame = (|| {
            let frame_end = record.body.len().checked_sub(2)?;
            record.body.ends_with(&[0xf7, 0x1f]).then_some(())?;
            let [terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            ((6..=10).contains(&terminal.slots.len())
                && terminal.slots.last().is_some_and(|slot| {
                    slot.offset.checked_add(slot.raw.len()) == Some(frame_end)
                }))
            .then_some(())?;
            let corners = &terminal.slots[terminal.slots.len() - 6..];
            Some((corners[0].offset, corners))
        })();
        let split_terminal_corner_frame = (|| {
            let frame_end = record.body.len().checked_sub(2)?;
            record.body.ends_with(&[0xf7, 0x1f]).then_some(())?;
            let [leading, terminal] = record.scalar_frames.as_slice() else {
                return None;
            };
            ((1..=2).contains(&leading.slots.len()) && terminal.slots.len() == 8).then_some(())?;
            let leading_end = leading
                .slots
                .iter()
                .try_fold(leading.offset, |cursor, slot| {
                    (slot.offset == cursor).then(|| cursor + slot.raw.len())
                })?;
            let terminal_end = terminal
                .slots
                .iter()
                .try_fold(terminal.offset, |cursor, slot| {
                    (slot.offset == cursor).then(|| cursor + slot.raw.len())
                })?;
            let [prefix, controls, trailer] = record.opaque_spans.as_slice() else {
                return None;
            };
            (prefix.offset == 0
                && prefix.raw.len() == leading.offset
                && controls.offset == leading_end
                && controls.raw.len() == terminal.offset.checked_sub(leading_end)?
                && trailer.offset == frame_end
                && trailer.raw.len() == 2
                && terminal_end == frame_end)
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
            let equal = std::array::from_fn::<_, 3, _>(|axis| {
                (values[axis] - values[axis + 3]).abs() <= EPS_SURFACE_AGREEMENT * scale
            });
            let mut held = equal
                .iter()
                .enumerate()
                .filter_map(|(axis, equal)| equal.then_some(axis));
            let Some(axis) = held.next() else {
                continue;
            };
            if held.next().is_some() {
                continue;
            }
            let mut origin = [0.0; 3];
            origin[axis] = values[axis];
            let normal = [
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS,
                UnitVector3::Z_AXIS,
            ][axis];
            let u_axis = if axis == 0 {
                UnitVector3::Y_AXIS
            } else {
                UnitVector3::X_AXIS
            };
            candidates.push(OutlinePlane {
                surface_id: record.surface_id,
                origin,
                normal,
                u_axis,
                offset: record.body_offset + offset,
            });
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

/// Place axis-aligned plane outlines whose support frame selects one proven
/// held coordinate even when other outline-coordinate relations are unresolved.
#[must_use]
pub(crate) fn frame_bound_outline_plane(
    record: &PlaneEnvelopeRecord,
    frames: &[PlaneLocalSystem],
) -> Option<OutlinePlane> {
    let vectors_agree = |first: UnitVector3, second: UnitVector3| {
        let first: [f64; 3] = Vector3::from(first).into();
        let second: [f64; 3] = Vector3::from(second).into();
        first.iter().zip(second).all(|(first, second)| {
            (first - second).abs() <= EPS_FRAME_AGREEMENT * first.abs().max(second.abs()).max(1.0)
        })
    };
    let mut support_frames = frames
        .iter()
        .filter(|frame| frame.surface_id == record.surface_id)
        .filter_map(|frame| {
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
    let shortened_held_coordinate = record.scalar_tokens.len() == 10
        && record.scalar_tokens[..8]
            .iter()
            .all(|token| !token.is_empty())
        && record.scalar_tokens[8..]
            .iter()
            .all(|token| token.is_empty())
        && !record.scalar_tokens[4 + axis].is_empty()
        && record.scalar_tokens[4 + axis] == record.scalar_tokens[7];
    if record.corner_coordinate_equal[axis] != Some(true) && !shortened_held_coordinate {
        return None;
    }
    let corners = match &record.envelope {
        PlaneEnvelope::Standard { corners_3d, .. } | PlaneEnvelope::Compact { corners_3d, .. } => {
            corners_3d
        }
    };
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
    let v = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(normal).cross(cadmpeg_ir::math::Vector3::from(u)),
    );
    let [[Some(u0), Some(v0)], [Some(u1), Some(v1)]] = *bounds_2d else {
        return false;
    };
    let points = [(u0, v0), (u0, v1), (u1, v0), (u1, v1)].map(|(a, b)| {
        std::array::from_fn::<_, 3, _>(|axis| origin[axis] + a * u[axis] + b * v[axis])
    });
    (0..3).all(|axis| {
        let (Some(a), Some(b)) = (corners_3d[0][axis], corners_3d[1][axis]) else {
            return false;
        };
        let low = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
        let high = points
            .iter()
            .map(|p| p[axis])
            .fold(f64::NEG_INFINITY, f64::max);
        let scale = a.abs().max(b.abs()).max(low.abs()).max(high.abs()).max(1.0);
        low.is_finite()
            && high.is_finite()
            && (a.min(b) - low).abs() <= EPS_FRAME_AGREEMENT * scale
            && (a.max(b) - high).abs() <= EPS_FRAME_AGREEMENT * scale
    })
}

fn envelope_reconciles_with_frames(
    record: &PlaneEnvelopeRecord,
    frames: &[PlaneLocalSystem],
) -> bool {
    let corners = match &record.envelope {
        PlaneEnvelope::Standard { corners_3d, .. } | PlaneEnvelope::Compact { corners_3d, .. } => {
            corners_3d
        }
    };
    let mut found = false;
    for frame in frames
        .iter()
        .filter(|frame| frame.surface_id == record.surface_id)
    {
        let frame = frame.frame();
        let (Some(origin), Some(normal)) = (frame.origin, frame.normal()) else {
            continue;
        };
        let mut axes = normal
            .iter()
            .enumerate()
            .filter_map(|(axis, value)| (value.abs() > EPS_AXIS_COMPONENT_NONZERO).then_some(axis));
        let (Some(axis), None) = (axes.next(), axes.next()) else {
            found = true;
            if !envelope_bounds_match_frame(record, &frame) {
                return false;
            }
            continue;
        };
        found = true;
        let (Some(first), Some(second)) = (corners[0][axis], corners[1][axis]) else {
            return false;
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
            return false;
        }
    }
    found
}

pub(crate) fn reconcile_plane_envelope_literals(
    envelopes: &mut [PlaneEnvelopeRecord],
    frames: &[PlaneLocalSystem],
    cache: &scalar::ScalarCache,
) {
    for record in envelopes {
        let has_frame = frames
            .iter()
            .any(|frame| frame.surface_id == record.surface_id && frame.has_complete_frame());
        let reconciles = |candidate: &PlaneEnvelopeRecord| {
            if has_frame {
                envelope_reconciles_with_frames(candidate, frames)
            } else {
                !outline_planes(std::slice::from_ref(candidate)).is_empty()
            }
        };
        if !matches!(record.envelope, PlaneEnvelope::Standard { .. }) || reconciles(record) {
            continue;
        }
        let body = record
            .body
            .strip_suffix(&[0xf7, 0x0c])
            .unwrap_or(&record.body);
        let Some(slots) =
            plane_envelope_scalar_slots_with_tokens_and_end(body, 10, cache).filter(|slots| {
                slots.consumed == body.len()
                    && slots
                        .slots
                        .iter()
                        .all(|slot| slot.0.is_some_and(f64::is_finite))
            })
        else {
            continue;
        };
        let legacy = PlaneEnvelopeRecord {
            surface_id: record.surface_id,
            body: record.body.clone(),
            envelope: PlaneEnvelope::Standard {
                bounds_2d: [
                    [slots.slots[0].0, slots.slots[1].0],
                    [slots.slots[2].0, slots.slots[3].0],
                ],
                corners_3d: [
                    [slots.slots[4].0, slots.slots[5].0, slots.slots[6].0],
                    [slots.slots[7].0, slots.slots[8].0, slots.slots[9].0],
                ],
            },
            corner_coordinate_equal: [
                slot_equality(&slots.slots[4], &slots.slots[7]),
                slot_equality(&slots.slots[5], &slots.slots[8]),
                slot_equality(&slots.slots[6], &slots.slots[9]),
            ],
            scalar_tokens: copied_plane_envelope_tokens(&slots)
                .into_iter()
                .map(Into::into)
                .collect(),
            row_offset: record.row_offset,
            offset: record.offset,
        };
        if reconciles(&legacy) {
            *record = legacy;
        }
    }
}

/// Derive outline plane equations and retain complete support-frame directions
/// for carrier constructions when available.
pub(crate) fn placed_outline_planes(
    envelopes: &[PlaneEnvelopeRecord],
    frames: &[PlaneLocalSystem],
) -> Vec<OutlinePlane> {
    let mut frame_bound = Vec::new();
    for record in envelopes {
        if let Some(plane) = frame_bound_outline_plane(record, frames) {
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

#[derive(Debug, Clone, Copy)]
struct SurfaceArrayFrame {
    start: usize,
    end: usize,
    count: usize,
}

/// The first occurrence of one needle at or after an offset.
///
/// A query at or after the previous one reuses the previous answer while that
/// answer still lies at or after the queried offset, so nondecreasing queries
/// read the haystack once.
struct ForwardFind<'a> {
    haystack: &'a [u8],
    needle: &'a [u8],
    /// The offset of the previous query and its answer.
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

    /// Return what `find(haystack, needle, from)` returns.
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
    let mut terminators = [b"crv_array\0".as_slice(), b"lo_array\0", b"qlt_array\0"]
        .map(|terminator| ForwardFind::new(payload, terminator));
    std::iter::from_fn(move || {
        loop {
            let label = find(payload, LABEL, search)?;
            let start = label + LABEL.len();
            search = start;
            if payload.get(start) != Some(&psb::token::ARRAY_OPEN) {
                continue;
            }
            let (count, after_count) = compact_int(payload, start + 1);
            if after_count == start + 1 {
                continue;
            }
            // The declared count is a slot extent every reader compares against a
            // `usize` length, so a count this target cannot address states no
            // frame.
            let Ok(count) = usize::try_from(count) else {
                continue;
            };
            let mut end = find(payload, LABEL, start).unwrap_or(payload.len());
            for terminator in &mut terminators {
                if let Some(offset) = terminator.at_or_after(after_count) {
                    end = end.min(offset);
                }
            }
            return Some(SurfaceArrayFrame {
                start: after_count,
                end,
                count,
            });
        }
    })
}

/// Discover positional rows from every `srf_array` namespace in `payload`.
/// The scan anchors on the surface-kind byte and validates both adjacent
/// compact-integer fields and the orientation/boundary discriminators. This
/// retains only byte-backed rows; a link target never inherits a kind. A
/// counted frame can contain unmaterialized slots, so validated rows are
/// retained even when their count does not equal the frame count. Consumers
/// that require a complete frame use [`counted_row_bounds`] or
/// [`complete_surface_array_bounds`].
pub(crate) fn rows(payload: &[u8]) -> Vec<SurfaceRow> {
    rows_with_boundaries(payload, BOUNDARY_TYPES)
}

/// Discover rows and their containing frame bounds from complete counted
/// `srf_array` frames.
pub(crate) fn counted_row_bounds(payload: &[u8]) -> Vec<(SurfaceRow, usize)> {
    let mut frames = surface_array_frames(payload).peekable();
    if frames.peek().is_none() {
        return Vec::new();
    }
    let candidates = rows(payload);
    let mut result = Vec::new();
    for frame in frames {
        let selected_count = candidates
            .iter()
            .filter(|row| row.offset >= frame.start && row.offset < frame.end)
            .count();
        if selected_count == frame.count {
            for row in candidates
                .iter()
                .filter(|row| row.offset >= frame.start && row.offset < frame.end)
            {
                result.push((row.clone(), frame.end));
            }
        }
    }
    result.as_mut_slice().sort_by_key(|(left, _)| left.offset);
    result
}

/// Return the byte bounds of complete counted `srf_array` frames.
///
/// A named prototype and its positional rows share one frame. Incomplete
/// frames are excluded so a prototype cannot join to a row in a neighboring
/// frame through section-wide adjacency.
pub(crate) fn complete_surface_array_bounds(payload: &[u8]) -> Vec<(usize, usize)> {
    complete_surface_array_bounds_for_rows(payload, &rows(payload))
}

fn complete_surface_array_bounds_for_rows(
    payload: &[u8],
    rows: &[SurfaceRow],
) -> Vec<(usize, usize)> {
    let mut frames = surface_array_frames(payload).peekable();
    if frames.peek().is_none() {
        return Vec::new();
    }
    let mut bounds = Vec::new();
    for frame in frames {
        if frame.count != 0
            && rows
                .iter()
                .filter(|row| row.offset >= frame.start && row.offset < frame.end)
                .count()
                == frame.count
        {
            bounds.push((frame.start, frame.end));
        }
    }
    bounds
}

/// Discover rows from a DEPDB `Sld_Xsections` surface namespace.
/// Named prototype rows use boundary type `00`; positional replays use `06`.
#[cfg(test)]
pub(crate) fn cross_section_rows(payload: &[u8]) -> Vec<SurfaceRow> {
    cross_section_rows_with_packed_readings(payload).0
}

/// Rows of the reading a payload passes over, in one counted `srf_array`
/// frame or outside every counted frame, that its kept reading lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackedRowReading {
    /// Offset of the first byte after the frame count.
    pub(crate) frame_start: Option<usize>,
    /// The reading the payload keeps.
    pub(crate) kept: KeptRowReading,
    /// Rows of the other reading that the kept reading lacks.
    pub(crate) replaced: usize,
}

/// The reading of `srf_array` row fields a payload keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptRowReading {
    /// The packed `c0..df XX YY` reading.
    Packed,
    /// The one- and two-byte reading.
    Compact,
}

fn rows_with_boundaries(payload: &[u8], boundary_types: &[BoundaryType]) -> Vec<SurfaceRow> {
    rows_and_packed_readings(payload, boundary_types).0
}

/// The candidates each counted frame retains: every candidate of a frame whose
/// count they do not exceed, or every candidate when no frame holds one. The
/// count is the frame's slot extent: a slot can lack a materialized
/// fixed-prefix header, and more headers than slots withhold the frame.
fn framed_rows(candidates: Vec<SurfaceRow>, frames: &[SurfaceArrayFrame]) -> Vec<SurfaceRow> {
    let mut framed = Vec::new();
    let mut saw_framed_candidate = false;
    for frame in frames {
        let inside: Vec<&SurfaceRow> = candidates
            .iter()
            .filter(|row| row.offset >= frame.start && row.offset < frame.end)
            .collect();
        saw_framed_candidate |= !inside.is_empty();
        if inside.len() <= frame.count {
            framed.extend(inside.into_iter().cloned());
        }
    }
    if saw_framed_candidate {
        framed
    } else {
        candidates
    }
}

/// Boundary filters whose kept rows decide the reading.
const READING_CHOICE_BOUNDARY_FILTERS: [&[BoundaryType]; 2] = [
    BOUNDARY_TYPES,
    &[BoundaryType::Code00, BoundaryType::Code06],
];

/// The two readings of one payload.
struct RowReadings {
    packed: Vec<SurfaceRow>,
    compact: Vec<SurfaceRow>,
    frames: Vec<SurfaceArrayFrame>,
}

impl RowReadings {
    fn new(payload: &[u8]) -> Self {
        Self {
            packed: row_candidates(payload, row_prefix::RowReading::Packed),
            compact: row_candidates(payload, row_prefix::RowReading::Compact),
            frames: surface_array_frames(payload).collect(),
        }
    }

    /// The start of the counted frame that holds `row`.
    fn frame_of(&self, row: &SurfaceRow) -> Option<usize> {
        self.frames
            .iter()
            .find(|frame| row.offset >= frame.start && row.offset < frame.end)
            .map(|frame| frame.start)
    }

    /// The rows a reading keeps with `boundary_types`.
    fn kept(&self, candidates: &[SurfaceRow], boundary_types: &[BoundaryType]) -> Vec<SurfaceRow> {
        framed_rows(
            candidates
                .iter()
                .filter(|row| boundary_types.contains(&row.boundary_type))
                .cloned()
                .collect(),
            &self.frames,
        )
    }

    /// Whether the packed reading keeps, under every choice filter, at least
    /// as many rows as the one- and two-byte reading in every counted frame
    /// and outside the frames.
    fn packed_chosen(&self) -> bool {
        READING_CHOICE_BOUNDARY_FILTERS
            .iter()
            .all(|boundary_types| {
                let packed = self.kept(&self.packed, boundary_types);
                let compact = self.kept(&self.compact, boundary_types);
                let mut available = BTreeMap::new();
                for row in &packed {
                    *available.entry(self.frame_of(row)).or_insert(0usize) += 1;
                }
                compact.iter().all(|row| {
                    let Some(count) = available.get_mut(&self.frame_of(row)) else {
                        return false;
                    };
                    if *count == 0 {
                        return false;
                    }
                    *count -= 1;
                    true
                })
            })
    }
}

/// Whether the payload keeps the packed `c0..df XX YY` reading of its rows.
pub(crate) fn packed_reading_chosen(payload: &[u8]) -> bool {
    RowReadings::new(payload).packed_chosen()
}

/// Rows with `boundary_types`, and the passed-over rows of the other reading.
///
/// The payload keeps its packed reading when, for every boundary filter in
/// [`READING_CHOICE_BOUNDARY_FILTERS`], it keeps at least as many rows as the
/// one- and two-byte reading in every counted frame and outside the frames.
/// Otherwise it keeps the one- and two-byte reading.
fn rows_and_packed_readings(
    payload: &[u8],
    boundary_types: &[BoundaryType],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    let readings = RowReadings::new(payload);
    let compact_rows = readings.kept(&readings.compact, boundary_types);
    let packed_rows = readings.kept(&readings.packed, boundary_types);
    let (kept, kept_rows, other_rows) = if readings.packed_chosen() {
        (KeptRowReading::Packed, packed_rows, compact_rows)
    } else {
        (KeptRowReading::Compact, compact_rows, packed_rows)
    };
    let mut replaced = BTreeMap::<Option<usize>, usize>::new();
    for row in other_rows.iter().filter(|row| !kept_rows.contains(row)) {
        *replaced.entry(readings.frame_of(row)).or_default() += 1;
    }
    let replaced = replaced
        .into_iter()
        .map(|(frame_start, replaced)| PackedRowReading {
            frame_start,
            kept,
            replaced,
        })
        .collect();
    (kept_rows, replaced)
}

/// Rows of every `srf_array` frame, and the passed-over rows of the other reading.
pub(crate) fn rows_with_packed_readings(
    payload: &[u8],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    rows_and_packed_readings(payload, BOUNDARY_TYPES)
}

/// Cross-section rows, and the passed-over rows of the other reading.
pub(crate) fn cross_section_rows_with_packed_readings(
    payload: &[u8],
) -> (Vec<SurfaceRow>, Vec<PackedRowReading>) {
    rows_and_packed_readings(payload, &[BoundaryType::Code00, BoundaryType::Code06])
}

fn row_candidates(payload: &[u8], reading: row_prefix::RowReading) -> Vec<SurfaceRow> {
    let mut result = Vec::new();
    let mut namespace_start = 0;
    while let Some(array) = find(payload, b"srf_array\0", namespace_start) {
        let start = array + b"srf_array\0".len();
        let end = find(payload, b"srf_array\0", start).unwrap_or(payload.len());
        namespace_start = start;
        let value = |label: &[u8]| {
            find_in(payload, label, start, end).and_then(|at| {
                row_prefix::named_row_field(payload, at + label.len(), end, reading)
                    .map(|value| (value, at))
            })
        };
        let typed_kind = find_in(payload, b"geom_type\0", start, end)
            .and_then(|at| payload.get(at + b"geom_type\0".len()))
            .and_then(|byte| SurfaceKind::from_byte(*byte));
        if let (Some((id, id_offset)), Some(kind), Some((feature_id, _)), Some((next_surface, _))) = (
            value(b"geom_id\0"),
            typed_kind,
            value(b"feat_id\0"),
            value(b"next_geom_ptr\0"),
        ) {
            let Some(orientation) = find_in(payload, b"orient\0", start, end)
                .and_then(|at| payload.get(at + b"orient\0".len()))
                .copied()
                .filter(|byte| matches!(byte, 0x01 | 0xf6))
            else {
                continue;
            };
            let Some(boundary_type) = find_in(payload, b"boundary_type\0", start, end)
                .and_then(|at| payload.get(at + b"boundary_type\0".len()))
                .copied()
                .and_then(BoundaryType::from_byte)
            else {
                continue;
            };
            result.push(SurfaceRow {
                id,
                kind,
                feature_id,
                reversed: orientation == 0xf6,
                boundary_type,
                next_surface,
                offset: id_offset,
            });
        }
    }
    let frames: Vec<SurfaceArrayFrame> = surface_array_frames(payload).collect();
    let frame_starts: Vec<usize> = frames.iter().map(|frame| frame.start).collect();
    let labels = row_prefix::frame_label_offsets(payload);
    for type_offset in 1..payload.len() {
        let Some(kind) = SurfaceKind::from_byte(payload[type_offset]) else {
            continue;
        };
        let limit = labels
            .get(labels.partition_point(|label| *label <= type_offset))
            .copied()
            .unwrap_or(payload.len());
        let containing_frame_start = frames
            .iter()
            .find(|frame| frame.start <= type_offset && type_offset < frame.end)
            .map(|frame| frame.start);
        let short = id_ending_at(payload, type_offset);
        let anchored = |start: usize| row_prefix::packed_id_anchored(payload, start, &frame_starts);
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
        result.push(SurfaceRow {
            id,
            kind,
            feature_id: prefix.feature_id,
            reversed: prefix.reversed,
            boundary_type: prefix.boundary_type,
            next_surface: prefix.next_surface,
            offset: id_start,
        });
    }
    result.as_mut_slice().sort_by_key(|left| left.offset);
    result.dedup_by_key(|row| row.offset);
    let mut prototype_parameter_spans = Vec::new();
    let mut prototype_parameter_gap_spans = Vec::new();
    for frame in named_prototype_frames(payload) {
        for parameter in frame.parameters {
            prototype_parameter_spans.push((parameter.value_offset, parameter.value_end));
            if parameter.filter_end > parameter.value_end {
                prototype_parameter_gap_spans.push((parameter.value_offset, parameter.filter_end));
            }
        }
    }
    result.retain(|row| {
        !prototype_parameter_spans
            .iter()
            .any(|(start, end)| row.offset >= *start && row.offset < *end)
    });
    // Bytes inside a parameter value are no row, so they leave before the
    // identifiers of the rows are compared.
    let mut id_counts = std::collections::BTreeMap::<u32, usize>::new();
    for row in &result {
        match id_counts.entry(row.id) {
            std::collections::btree_map::Entry::Occupied(mut entry) => *entry.get_mut() += 1,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(1);
            }
        }
    }
    result.retain(|row| id_counts.get(&row.id) == Some(&1));
    // A truncated prototype field can be followed by bytes before the next
    // named field that match a row header by accident. Retire those candidates
    // only when the containing counted frame would otherwise be overfull (which
    // makes framed_rows discard the whole frame); a normal frame keeps them.
    if !prototype_parameter_gap_spans.is_empty() {
        let mut retire = vec![false; result.len()];
        for frame in &frames {
            let inside = result
                .iter()
                .filter(|row| row.offset >= frame.start && row.offset < frame.end)
                .count();
            if inside <= frame.count {
                continue;
            }
            for (index, row) in result.iter().enumerate() {
                if row.offset >= frame.start
                    && row.offset < frame.end
                    && prototype_parameter_gap_spans
                        .iter()
                        .any(|(start, end)| row.offset >= *start && row.offset < *end)
                {
                    retire[index] = true;
                }
            }
        }
        result = result
            .into_iter()
            .zip(retire)
            .filter_map(|(row, retire)| (!retire).then_some(row))
            .collect();
    }
    result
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
    "params",
    "dum_array",
    "data_dbls",
    "data_type",
];

fn prototype_parameter_allowed(family: &SurfacePrototypeFamily, name: &str) -> bool {
    PROTOTYPE_PARAMETER_NAMES.contains(&name)
        && !(matches!(family, SurfacePrototypeFamily::Torus(_))
            && matches!(name, "i_pnts" | "i_points" | "c_pnts"))
}

/// The decoded value of one named prototype field, or the field's bytes when
/// no form states it.
///
/// A bounded scalar body that the decoder refuses states why. The reason names
/// the record, the field, the declared slot count and the slot and byte the
/// refusal stands at, and it reaches `refusals` so the refusal names its
/// instance instead of leaving only an opaque body behind.
fn named_surface_value(
    ctx: &DecodeContext<'_>,
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    cache: &scalar::ScalarCache,
    record: &dyn std::fmt::Display,
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<SurfaceNamedValue, CodecError> {
    let mut refusal = ScalarBodyRefusal::default();
    let mut grid = None;
    if body.first() == Some(&psb::token::SCALAR_BODY) {
        let (dimensions, dimensions_end) = compact_int(body, 1);
        let (count, values_start) = compact_int(body, dimensions_end);
        let slot_count = usize::try_from(dimensions).ok().and_then(|dimensions| {
            usize::try_from(count)
                .ok()
                .and_then(|count| dimensions.checked_mul(count))
        });
        if slot_count.is_some_and(|slot_count| {
            crate::scalar::admitted_scalar_body(body, dimensions_end, values_start, slot_count)
                .is_some()
        }) {
            grid = arrays::DimensionedScalars::extent(dimensions, count);
        }
    }
    if let Some(value) =
        parsed_named_surface_value(ctx, family, name, body, cache, &mut refusal, grid)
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
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
    grid: Option<arrays::ScalarExtent<[u32; 2]>>,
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
    if name == "flip" {
        if body.first() == Some(&0xf1) {
            let (value, end) = compact_int(body, 1);
            if end > 1 && end == body.len() {
                return Some(Ok(SurfaceNamedValue::CompactInt(value)));
            }
        }
        return None;
    }
    if name == "offset_type" {
        let (value, separator) = compact_int(body, 0);
        if let Some(reference_start) = separator.checked_add(2) {
            if separator > 0
                && body
                    .get(separator..)
                    .is_some_and(|rest| rest.starts_with(&[0xf1, psb::token::ENTITY_REF]))
            {
                let (reference, end) = psb::reference_id(body, reference_start).ok()?;
                if reference != 0 && end == body.len() {
                    return Some(Ok(SurfaceNamedValue::CompactInt(value)));
                }
            }
        }
        return None;
    }
    if body.first() == Some(&psb::token::ARRAY_OPEN) {
        let (count, mut cursor) = compact_int(body, 1);
        if cursor > 1 {
            let values_start = cursor;
            if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
                if let Ok((start_id, next)) = psb::reference_id(body, cursor + 1) {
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
            }
            if matches!(name, "u_params" | "v_params") {
                // Each declared slot is at least a one-byte scalar token in the
                // value bytes, so the count cannot exceed the remaining bytes.
                let remaining = body.get(values_start..)?;
                bounded_len(u64::from(count), 1, remaining.len())?;
                let extent = arrays::CountedScalars::extent(count)?;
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
            let mut values = Vec::new();
            for _ in 0..count {
                let (value, next) = if name == "parent_feats" {
                    let (value, next) = psb::packed_compact_int(body, cursor)?;
                    (value, next)
                } else {
                    compact_int(body, cursor)
                };
                if next == cursor {
                    break;
                }
                values.push(value);
                cursor = next;
            }
            if Some(values.len()) == usize::try_from(count).ok() && cursor == body.len() {
                return Some(Ok(SurfaceNamedValue::CompactIntArray(values)));
            }
            if name == "parent_feats" && parent_feature_array_trailer(&body[cursor..]) {
                return Some(Ok(SurfaceNamedValue::CompactIntArray(values)));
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
    if body.first() == Some(&psb::token::SCALAR_BODY) {
        let (dimensions, dimensions_end) = compact_int(body, 1);
        let (count, values_start) = compact_int(body, dimensions_end);
        let slot_count = usize::try_from(dimensions).ok().and_then(|dimensions| {
            usize::try_from(count)
                .ok()
                .and_then(|count| dimensions.checked_mul(count))
        });
        let remaining = slot_count.and_then(|slot_count| {
            crate::scalar::admitted_scalar_body(body, dimensions_end, values_start, slot_count)
        })?;
        let extent = grid?;
        let slot_count = extent.len();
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
            let slots =
                named_spline_scalar_slots(family, name, remaining, slot_count, cache, refusal)?;
            arrays::DimensionedScalars::from_tokens(extent, slots)?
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
        let (value, end) = compact_int(body, 0);
        if end == body.len() && end != 0 {
            return Some(Ok(SurfaceNamedValue::CompactInt(value)));
        }
        return None;
    }
    if let Some((values, _)) = named_scalar_sequence(name, body, cache) {
        return Some(Ok(SurfaceNamedValue::ScalarSequence(values)));
    }
    let (value, end) = compact_int(body, 0);
    if !scalar_field && end == body.len() && end != 0 {
        Some(Ok(SurfaceNamedValue::CompactInt(value)))
    } else {
        None
    }
}

/// Decode the leading scalar-token sequence of a named prototype field body.
///
/// A structural control byte ends the sequence. A control byte inside a
/// scalar token payload belongs to that scalar and is consumed with it.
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
            Some((if body[cursor] == 0x0d { 0.25 } else { 0.5 }, cursor + 1))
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
    /// End of this prototype field's byte region when it is cut at a compound
    /// close: the bytes before the next named field are still prototype data,
    /// but only retired when a counted frame would otherwise be overfull.
    filter_end: usize,
}

/// The start of the next named-record header at or after `from`, before `end`.
fn next_named_record_header(payload: &[u8], from: usize, end: usize) -> Option<usize> {
    let limit = end.min(payload.len());
    let mut cursor = from;
    while cursor < limit {
        let offset = payload
            .get(cursor..limit)?
            .iter()
            .position(|byte| *byte == psb::token::NAMED_RECORD)?;
        let at = cursor + offset;
        if named_record_length(payload, at).is_some_and(|length| at + length <= limit) {
            return Some(at);
        }
        cursor = at + 1;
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
                    let invalid = error
                        .error_len()
                        .unwrap_or(remaining.len() - error.valid_up_to());
                    remaining = &remaining[error.valid_up_to() + invalid..];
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
    let mut search = 0;
    let mut record_terminators = [
        b"srf_prim_ptr\0".as_slice(),
        b"\xe0\x00entity_ptr(",
        b"crv_array\0",
        b"lo_array\0",
        b"qlt_array\0",
    ]
    .map(|terminator| ForwardFind::new(payload, terminator));
    while let Some(record_start) = find(payload, b"srf_prim_ptr(", search) {
        let family_start = record_start + b"srf_prim_ptr(".len();
        let Some(close) = find(payload, b")\0", family_start) else {
            break;
        };
        let family_bytes = &payload[family_start..close];
        let family = match std::str::from_utf8(family_bytes) {
            Ok(name) => SurfacePrototypeFamily::from_known_name(name)
                .unwrap_or_else(|| SurfacePrototypeFamily::Other(name.to_owned())),
            Err(_) => {
                SurfacePrototypeFamily::Other(format!("{}", LossyPrototypeName(family_bytes)))
            }
        };
        let mut record_end = find(payload, b"srf_prim_ptr(", close + 2).unwrap_or(payload.len());
        for terminator in &mut record_terminators {
            if let Some(at) = terminator.at_or_after(close + 2) {
                record_end = record_end.min(at);
            }
        }
        let mut named = Vec::new();
        for token in psb::tokens(&payload[close + 2..record_end]) {
            let token_offset = close + 2 + token.offset;
            if token.kind == psb::TokenKind::NamedRecord
                && named_record_length(payload, token_offset) == Some(token.length)
            {
                named.push((token_offset, token.length));
            }
        }
        for token_offset in close + 2..record_end {
            let Some(length) = named_record_length(payload, token_offset) else {
                continue;
            };
            let name_start = token_offset + 2;
            let name_end = token_offset + length - 1;
            let name = std::str::from_utf8(&payload[name_start..name_end]).ok();
            if name.is_some_and(|name| prototype_parameter_allowed(&family, name)) {
                named.push((token_offset, length));
            }
        }
        named.sort_unstable_by(Ord::cmp);
        named.dedup();
        let mut owned_scalar_end = close + 2;
        named.retain(|(token_offset, token_length)| {
            if *token_offset < owned_scalar_end {
                return false;
            }
            let name_start = *token_offset + 2;
            let name_end = *token_offset + *token_length - 1;
            if let Ok(name) = std::str::from_utf8(&payload[name_start..name_end]) {
                if prototype_parameter_allowed(&family, name) {
                    let value_offset = *token_offset + *token_length;
                    if let Some(length) = named_vector_scalar_body_len(
                        &family,
                        name,
                        &payload[value_offset..record_end],
                        cache,
                    ) {
                        owned_scalar_end = value_offset + length;
                    }
                }
            }
            true
        });
        let mut parameters = Vec::new();
        for (position, (token_offset, token_length)) in named.iter().copied().enumerate() {
            let name_start = token_offset + 2;
            let name_end = token_offset + token_length - 1;
            let Some(name) = std::str::from_utf8(&payload[name_start..name_end]).ok() else {
                continue;
            };
            if !prototype_parameter_allowed(&family, name) {
                continue;
            }
            let value_offset = token_offset + token_length;
            let mut value_end = named
                .get(position + 1)
                .map_or(record_end, |(next, _)| *next);
            let field_end = value_end;
            let mut truncated_at_close = false;
            let scalar_body = payload.get(value_offset) == Some(&psb::token::SCALAR_BODY);
            let named_vector_length = named_vector_scalar_body_len(
                &family,
                name,
                &payload[value_offset..record_end],
                cache,
            );
            if let Some(length) = named_vector_length {
                value_end = value_offset + length;
            } else if !scalar_body {
                let scalar_sequence = matches!(
                    name,
                    "radius" | "radius1" | "radius2" | "par_v_0" | "par_v_1" | "half_angle"
                )
                .then(|| named_scalar_sequence(name, &payload[value_offset..value_end], cache))
                .flatten();
                if let Some((_, length)) = scalar_sequence {
                    let scalar_end = value_offset + length;
                    value_end = scalar_end;
                    if scalar_end < field_end {
                        if let Some(compound_close) = psb::tokens(&payload[scalar_end..field_end])
                            .find(|token| token.kind == psb::TokenKind::CompoundClose)
                        {
                            value_end = scalar_end + compound_close.offset;
                            truncated_at_close = true;
                        } else {
                            value_end = field_end;
                        }
                    }
                } else if let Some(compound_close) = psb::tokens(&payload[value_offset..value_end])
                    .find(|token| token.kind == psb::TokenKind::CompoundClose)
                {
                    value_end = value_offset + compound_close.offset;
                    truncated_at_close = true;
                }
            }
            if scalar_body {
                let mut bounded = false;
                if name == "local_sys" {
                    if let Some(length) =
                        bounded_local_system_body_len(&payload[value_offset..value_end], cache)
                    {
                        let end = value_offset + length;
                        let remaining = &payload[end..value_end];
                        if remaining.is_empty()
                            || remaining.first() == Some(&psb::token::COMPOUND_CLOSE)
                            || prototype_block_close(remaining) == Some(0)
                        {
                            value_end = end;
                            bounded = true;
                        }
                    }
                }
                if let Some(close) = prototype_block_close(&payload[value_offset..value_end]) {
                    value_end = value_offset + close;
                } else if !bounded && named_vector_length.is_none() {
                    // No count of slots states where this body ends, and the
                    // bytes to the next named field can hold surface rows: it
                    // ends at its first compound close.
                    if let Some(compound_close) = psb::tokens(&payload[value_offset..value_end])
                        .find(|token| token.kind == psb::TokenKind::CompoundClose)
                    {
                        value_end = value_offset + compound_close.offset;
                        truncated_at_close = true;
                        if let Some(close) =
                            prototype_block_close(&payload[value_offset..value_end])
                        {
                            value_end = value_offset + close;
                        }
                    }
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
            });
        }
        frames.push(NamedPrototypeFrame {
            family,
            parameters,
            offset: record_start,
        });
        search = close + 2;
    }
    frames.as_mut_slice().sort_by_key(|left| left.offset);
    frames
}

/// The start of a terminal `f1 f7 <nonzero reference>` prototype block close
/// in a field body, optionally followed by a compound close.
fn prototype_block_close(body: &[u8]) -> Option<usize> {
    let trimmed = body
        .strip_suffix(&[psb::token::COMPOUND_CLOSE])
        .unwrap_or(body);
    (0..trimmed.len()).rev().find(|&start| {
        trimmed.get(start..start + 2) == Some(&[0xf1, psb::token::ENTITY_REF])
            && psb::reference_id(trimmed, start + 2)
                .is_ok_and(|(reference, end)| reference != 0 && end == trimmed.len())
    })
}

/// The byte length of a named bounded `f9` `local_sys` scalar body up to its
/// last declared slot, without requiring the end of `body`.
fn bounded_local_system_body_len(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    (body.first() == Some(&psb::token::SCALAR_BODY)).then_some(())?;
    let (dimensions, dimensions_end) = compact_int(body, 1);
    let (count, values_start) = compact_int(body, dimensions_end);
    (dimensions_end > 1 && values_start > dimensions_end).then_some(())?;
    let slot_count = usize::try_from(dimensions)
        .ok()?
        .checked_mul(usize::try_from(count).ok()?)?;
    let mut refusal = ScalarBodyRefusal::default();
    let (_, consumed) = sequential_named_local_system_prefix(
        &body[values_start..],
        slot_count,
        cache,
        &mut refusal,
    )?;
    Some(values_start + consumed)
}

/// Decode bounded named surface-prototype parameter records.
/// Bounded named `srf_prim_ptr(<kind>)` prototype records in `payload`.
///
/// A named field whose bounded scalar body the decoder refuses is retained
/// opaque and stated in `refusals`, against the prototype record and field
/// that hold it.
pub(crate) fn named_prototype_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Vec<SurfacePrototypeRecord>, CodecError> {
    named_prototype_records_for_family(ctx, payload, refusals, None)
}

pub(crate) fn named_cylinder_prototype_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Vec<SurfacePrototypeRecord>, CodecError> {
    named_prototype_records_for_family(
        ctx,
        payload,
        refusals,
        Some(&SurfacePrototypeFamily::Cylinder),
    )
}

fn named_prototype_records_for_family(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    refusals: &mut crate::lane_refusal::LaneRefusals,
    family: Option<&SurfacePrototypeFamily>,
) -> Result<Vec<SurfacePrototypeRecord>, CodecError> {
    let cache = scalar::ScalarCache::from_section(payload);
    let mut records = Vec::new();
    for frame in named_prototype_frames_cached(&cache, payload) {
        if family.is_some_and(|family| *family != frame.family) {
            continue;
        }
        let mut parameters = Vec::new();
        for range in frame.parameters {
            let body = payload[range.value_offset..range.value_end].to_vec();
            let value = named_surface_value(
                ctx,
                &frame.family,
                range.name,
                &body,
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

fn decode_row_scalar(
    kind: SurfaceKind,
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    if kind == SurfaceKind::Plane && body.get(offset) == Some(&0x04) {
        return Some((f64::from_bits(0x3fef_ffff_ffff_ffff), offset + 1));
    }
    if kind == SurfaceKind::TorusOrSphere {
        scalar::decode_in_torus_row_lane(body, offset, cache)
    } else {
        scalar::decode_in_surface_row_lane(body, offset, cache)
    }
}

fn torus_outline_markers(body: &[u8]) -> impl Iterator<Item = (usize, usize, u32)> + '_ {
    (0..body.len()).filter_map(|offset| {
        (body.get(offset..offset + 3) == Some(&[0x01, 0x12, 0x50])).then_some(())?;
        let (selector, end) = compact_int(body, offset + 3);
        (end > offset + 3).then_some((offset, end, selector))
    })
}

fn torus_radius_override_layout(body: &[u8]) -> Option<TorusRadiusOverrideLayout> {
    let mut markers = body
        .windows(2)
        .enumerate()
        .filter(|(_, bytes)| *bytes == [0x18, 0x0d]);
    let (offset, _) = markers.next()?;
    markers.next().is_none().then_some(())?;
    let radius2_start = offset + 2;
    let (stored_radius2, radius2_end) = scalar::decode(body, radius2_start)?;
    let radius1_marker = (radius2_end..=radius2_end.checked_add(1)?)
        .find(|candidate| body.get(*candidate) == Some(&0x0e))?;
    let mut radius1_candidates = (radius1_marker + 1..=radius1_marker + 2).filter_map(|start| {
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
                cursor += 1;
                continue;
            }
            if outline_markers
                .iter()
                .any(|(offset, _, _)| cursor < *offset && next > *offset)
            {
                cursor += 1;
                continue;
            }
            if radius_layout.is_some_and(|layout| {
                cursor < layout.overrides.offset && next > layout.overrides.offset
            }) {
                cursor += 1;
                continue;
            }
            if cone_half_angle.is_some_and(|layout| cursor < layout.start && next > layout.start) {
                cursor += 1;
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
            cursor += 1;
        }
    }
    tokens
}

fn first_coordinate_plane_corner_tokens(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<[(f64, usize, usize); 6]> {
    let frame_end = if body.ends_with(&[0xf7, 0x0c]) {
        body.len() - 2
    } else {
        body.len()
    };
    let mut candidates = (0..frame_end).filter_map(|start| {
        (start >= 3 && body.get(start - 3..start) == Some(&[0x00, 0x0c, 0x9a])).then_some(())?;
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
        cursor = token.offset + token.raw.len();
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
        let mut end = start + 1;
        while end < tokens.len()
            && tokens[end - 1].offset + tokens[end - 1].raw.len() == tokens[end].offset
        {
            end += 1;
        }
        let mut slots = Vec::new();
        for token in &tokens[start..end] {
            slots.push(SurfaceParameterScalar {
                value: token.value,
                raw: (token.raw.to_vec()).into(),
                offset: token.offset,
            });
        }
        frames.push(SurfaceParameterScalarFrame {
            offset: tokens[start].offset,
            slots,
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
    let last = frame.slots.last()?;
    (last.offset + last.raw.len() == body.len()).then_some(frame)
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
    (first_u.offset + first_u.raw.len() == first_v.offset
        && body.get(first_v.offset + first_v.raw.len()..second_u.offset)
            == Some(&[0x00, 0x0c, 0x98][..])
        && second_u.offset + second_u.raw.len() == second_v.offset
        && second_v.offset + second_v.raw.len() == orientation.offset
        && orientation.raw == [0x0d]
        && orientation.value == Some(-1.0)
        && matches!(
            body.get(orientation.offset + orientation.raw.len()..),
            Some([] | [0xf7, 0x17])
        ))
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
    let field_type = *body.get(offset + 1)?;
    (field_type <= 0x24).then_some(())?;
    let name = body.get(offset + 2..)?;
    let name_len = name.iter().take(96).position(|byte| *byte == 0)?;
    let name = name.get(..name_len)?;
    (!name.is_empty()
        && name[0].is_ascii_alphabetic()
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'(' | b')')))
    .then_some(name_len + 3)
}

fn named_record_boundary(
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    if kind == SurfaceKind::Cylinder {
        if let Some((_, _, end)) = cylinder_frame_readers::bounded_rotation_envelope(body, cache) {
            if body
                .get(end..)?
                .starts_with(b"\xe0\x00srf_prim_ptr(cylinder)\0")
            {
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
    let mut cursor = 0;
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
                cursor += 1;
                continue;
            }
            cursor = next;
        } else {
            cursor += 1;
        }
    }
    None
}

/// Decode bounded parameter bodies for positional `srf_array` rows. Framing a
/// plane body can stop a local-system search at a work cap; its loss goes to
/// `losses`.
pub(crate) fn parameter_records_with_losses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    parameter_records_for_rows(ctx, payload, &rows(payload), losses)
}

#[cfg(test)]
pub(crate) fn parameter_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    parameter_records_with_losses(ctx, payload, &mut Vec::new())
}

/// Decode bounded positional parameter bodies from a DEPDB cross-section
/// surface namespace.
#[cfg(test)]
pub(crate) fn cross_section_parameter_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    parameter_records_for_rows(ctx, payload, &cross_section_rows(payload), losses)
}

#[derive(Debug, Clone, Copy)]
struct InlineSurfaceEnvelope {
    /// Axial parameter bounds.
    axial: [f64; 2],
    /// Two model-space outline corners.
    corners: [[Option<f64>; 3]; 2],
    /// Offset of the envelope close relative to the bounded row body.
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
    RuledArcZ(PositionalRuledArcZFrame),
}

#[derive(Debug, Clone, Copy)]
struct InlineSurfaceBody {
    rotation_frame: bool,
    terminal_close: Option<usize>,
    matrix_frame: bool,
    carrier: Option<InlineSurfaceCarrier>,
    rotation_cylinder: bool,
    type26_minor_radius: InlineType26MinorRadius,
    withheld_cone_origin_start: Option<usize>,
}

fn withheld_inline_cone_origin(start: usize) -> InlineSurfaceBody {
    InlineSurfaceBody {
        rotation_frame: false,
        terminal_close: None,
        matrix_frame: false,
        carrier: None,
        rotation_cylinder: false,
        type26_minor_radius: InlineType26MinorRadius::Absent,
        withheld_cone_origin_start: Some(start),
    }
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
// resource-cap: MAX_INLINE_FRAME_CANDIDATES = 1
const MAX_INLINE_FRAME_CANDIDATES: usize = 24;

fn observe_inline_type26_radius(
    evidence: &mut InlineType26MinorRadius,
    kind: SurfaceKind,
    local: &[u8],
    local_start: usize,
    frame: ResolvedInlineLocalSystemFrame,
    cache: &scalar::ScalarCache,
) {
    if kind != SurfaceKind::TorusOrSphere || inline_suffix_frame_directions(frame).is_none() {
        return;
    }
    let decode_radius = |cursor| scalar::decode_type26_radius_slot(local, cursor, cache);
    let Some((major, cursor)) = decode_radius(frame.cursor) else {
        return;
    };
    let Some((minor, end)) = decode_radius(cursor) else {
        return;
    };
    if end == local.len() {
        if major.is_finite() && major >= 0.0 && minor.is_finite() && minor > 0.0 {
            evidence.observe(major, minor, local_start + frame.cursor, local_start + end);
        } else {
            *evidence = InlineType26MinorRadius::Withheld;
        }
    }
}

fn inline_surface_body(
    ctx: &DecodeContext<'_>,
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    if kind == SurfaceKind::Extrusion(ExtrusionVariant::Linear) {
        if let Some(ruled) = ruled_arc_z::decode_ruled_arc_z_body(body, cache) {
            return Ok(Some(InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: ruled.terminal_close,
                matrix_frame: false,
                carrier: Some(InlineSurfaceCarrier::RuledArcZ(ruled.frame)),
                rotation_cylinder: false,
                type26_minor_radius: InlineType26MinorRadius::Absent,
                withheld_cone_origin_start: None,
            }));
        }
    }
    if kind == SurfaceKind::Cone {
        if let Some(layout) = revolution::inline_cone_body(body, cache) {
            return Ok(Some(layout));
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
    let legacy = legacy_inline_surface_body(ctx, kind, body, cache)?;
    Ok(if legacy.is_some_and(|layout| layout.carrier.is_some()) {
        legacy
    } else {
        matrix.or(legacy)
    })
}

/// The complete-rotation or coordinate-axis carrier of a floating rotation body.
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
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    if kind == SurfaceKind::Cone {
        let operands = bounded_support_apex_cone_operands(body, cache);
        let mut terminal_close: Option<usize> = None;
        for operand in operands {
            if terminal_close.is_some_and(|previous| previous.checked_add(1) != Some(operand.start))
            {
                break;
            }
            terminal_close = Some(operand.angle.end);
        }
        if let Some(terminal_close) =
            terminal_close.filter(|close| body.get(*close) == Some(&psb::token::COMPOUND_CLOSE))
        {
            return Ok(Some(InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: Some(terminal_close),
                matrix_frame: false,
                carrier: decode_positional_cone_frame(body, cache).map(InlineSurfaceCarrier::Cone),
                rotation_cylinder: false,
                type26_minor_radius: InlineType26MinorRadius::Absent,
                withheld_cone_origin_start: None,
            }));
        }
    }
    let standard_envelope = decode_inline_surface_envelope(kind, body, cache);
    let four_bound_envelope = decode_inline_four_bound_cylinder_envelope(kind, body, cache);
    let referenced_envelope = decode_inline_referenced_cylinder_envelope(kind, body, cache);
    let selector_envelope = decode_inline_selector_cylinder_envelope(kind, body, cache);
    let Some(envelope) = standard_envelope
        .or(four_bound_envelope)
        .or(referenced_envelope)
        .or(selector_envelope)
    else {
        return inline_surface_suffix_body(ctx, kind, body, cache);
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
        let mut type26_minor_radius = InlineType26MinorRadius::Absent;
        let mut explicit_count = 0;
        let mut structurally_complete = false;
        let mut geometric_interpretation_count = 0;
        let mut first_carrier = None;
        let mut conflicting_carriers = false;
        let mut withheld_cone_origin_start = None;
        if kind == SurfaceKind::Cone {
            if let Some(angle) = terminal_cone_half_angle_layout(local) {
                if let Some(frame) =
                    decode_support_apex_cone_frame(&local[..angle.start], angle.value, cache)
                {
                    structurally_complete = true;
                    geometric_interpretation_count += 1;
                    first_carrier = Some(InlineSurfaceCarrier::Cone(frame));
                }
            }
        }
        for prefix in scalar::decode_inline_non_plane_local_system_prefix(ctx, local, cache)? {
            explicit_count += usize::from(matches!(
                prefix,
                scalar::InlineNonPlaneLocalSystemPrefix::Explicit(_)
            ));
            if kind == SurfaceKind::Cone
                && unresolved_compact_cone_origin(local, prefix, cache).is_some_and(|cursor| {
                    inline_surface_suffix(kind, local, cursor, cache).is_some()
                })
            {
                withheld_cone_origin_start = Some(local_start);
                structurally_complete = true;
                geometric_interpretation_count += 1;
                conflicting_carriers = true;
                continue;
            }
            let mut frame_count = 0;
            for frame in inline_resolved_frames(ctx, local, prefix, cache)? {
                frame_count += 1;
                type26_minor_radius.saturate(frame_count, scalar::MAX_INLINE_ORIGIN_CANDIDATES);
                observe_inline_type26_radius(
                    &mut type26_minor_radius,
                    kind,
                    local,
                    local_start,
                    frame,
                    cache,
                );
                if inline_surface_suffix(kind, local, frame.cursor, cache).is_none() {
                    continue;
                }
                structurally_complete = true;
                if inline_frame_directions(frame).is_none() {
                    continue;
                }
                geometric_interpretation_count += 1;
                if let Some(carrier) = inline_surface_carrier(kind, envelope, local, frame, cache) {
                    if first_carrier.is_some_and(|first| first != carrier) {
                        conflicting_carriers = true;
                    } else {
                        first_carrier = Some(carrier);
                    }
                }
            }
        }
        type26_minor_radius.saturate(explicit_count, scalar::MAX_INLINE_EXPLICIT_FRAME_CANDIDATES);
        if !structurally_complete || geometric_interpretation_count == 0 {
            continue;
        }
        let carrier = if conflicting_carriers {
            None
        } else {
            first_carrier
        };
        let layout = InlineSurfaceBody {
            rotation_frame: false,
            terminal_close: Some(terminal_close),
            matrix_frame: false,
            carrier,
            rotation_cylinder: false,
            type26_minor_radius,
            withheld_cone_origin_start,
        };
        merge_inline_layout(&mut sole_layout, &mut ambiguous_layout, &layout);
        if ambiguous_layout && kind != SurfaceKind::Cone {
            return Ok(None);
        }
    }
    if sole_layout.is_some() {
        Ok(finish_inline_layout(sole_layout.as_ref(), ambiguous_layout))
    } else {
        inline_surface_suffix_body(ctx, kind, body, cache)
    }
}

/// Decode the local-system suffix form used by positional rows that have no
/// axial envelope. The terminal close is part of the row grammar, so a frame
/// is admitted only when its exact suffix ends immediately before that close.
fn inline_surface_suffix_body(
    ctx: &DecodeContext<'_>,
    kind: SurfaceKind,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Result<Option<InlineSurfaceBody>, CodecError> {
    let mut sole_layout = None;
    let mut ambiguous_layout = false;
    let mut discovery_saturated = false;
    let local_starts =
        std::iter::once(0).chain(body.iter().enumerate().filter_map(|(offset, byte)| {
            (*byte == psb::token::COMPOUND_CLOSE).then_some(offset + 1)
        }));
    for local_start in local_starts {
        let Some(local) = body.get(local_start..) else {
            return Ok(None);
        };
        let mut terminal_closes = [0usize; MAX_INLINE_FRAME_CANDIDATES];
        let mut close_count = 0;
        let mut discovery_explicit_count = 0;
        let mut discovery_withheld_origin = None;
        for prefix in scalar::decode_inline_non_plane_local_system_prefix(ctx, local, cache)? {
            discovery_explicit_count += usize::from(matches!(
                prefix,
                scalar::InlineNonPlaneLocalSystemPrefix::Explicit(_)
            ));
            if kind == SurfaceKind::Cone {
                if let Some(cursor) = unresolved_compact_cone_origin(local, prefix, cache) {
                    if let Some((_, end)) =
                        decode_inline_surface_suffix_at(kind, local, cursor, cache)
                            .filter(|(_, end)| local.get(*end) == Some(&psb::token::COMPOUND_CLOSE))
                    {
                        discovery_withheld_origin = Some(local_start);
                        let Some(target) = terminal_closes.get_mut(close_count) else {
                            return Ok(Some(withheld_inline_cone_origin(local_start)));
                        };
                        *target = end;
                        close_count += 1;
                        continue;
                    }
                }
            }
            let mut discovery_origin_count = 0;
            for frame in inline_resolved_frames(ctx, local, prefix, cache)? {
                discovery_origin_count += 1;
                discovery_saturated |=
                    discovery_origin_count >= scalar::MAX_INLINE_ORIGIN_CANDIDATES;
                if let Some((_, end)) =
                    decode_inline_surface_suffix_at(kind, local, frame.cursor, cache)
                {
                    if local.get(end) == Some(&psb::token::COMPOUND_CLOSE) {
                        *match terminal_closes.get_mut(close_count) {
                            Some(value) => value,
                            None => {
                                return Ok(discovery_withheld_origin
                                    .map(withheld_inline_cone_origin)
                                    .or_else(|| finish_inline_layout(sole_layout.as_ref(), true)))
                            }
                        } = end;
                        close_count += 1;
                    }
                }
            }
        }
        discovery_saturated |=
            discovery_explicit_count >= scalar::MAX_INLINE_EXPLICIT_FRAME_CANDIDATES;
        terminal_closes[..close_count].sort_unstable_by(Ord::cmp);
        let mut previous_close = None;
        for relative_close in terminal_closes[..close_count].iter().copied() {
            if previous_close == Some(relative_close) {
                continue;
            }
            previous_close = Some(relative_close);
            let terminal_close = local_start + relative_close;
            let Some(local) = body.get(local_start..terminal_close) else {
                return Ok(None);
            };
            let mut type26_minor_radius = InlineType26MinorRadius::Absent;
            let mut explicit_count = 0;
            let mut structurally_complete = false;
            let mut geometric_interpretation_count = 0;
            let mut carriers = [None; MAX_INLINE_FRAME_CANDIDATES];
            let mut carrier_count = 0;
            let mut withheld_cone_origin_start = None;
            for prefix in scalar::decode_inline_non_plane_local_system_prefix(ctx, local, cache)? {
                explicit_count += usize::from(matches!(
                    prefix,
                    scalar::InlineNonPlaneLocalSystemPrefix::Explicit(_)
                ));
                if kind == SurfaceKind::Cone
                    && unresolved_compact_cone_origin(local, prefix, cache).is_some_and(|cursor| {
                        inline_surface_suffix(kind, local, cursor, cache).is_some()
                    })
                {
                    withheld_cone_origin_start = Some(local_start);
                    structurally_complete = true;
                    geometric_interpretation_count += 1;
                    continue;
                }
                let mut frame_count = 0;
                for frame in inline_resolved_frames(ctx, local, prefix, cache)? {
                    frame_count += 1;
                    type26_minor_radius.saturate(frame_count, scalar::MAX_INLINE_ORIGIN_CANDIDATES);
                    observe_inline_type26_radius(
                        &mut type26_minor_radius,
                        kind,
                        local,
                        local_start,
                        frame,
                        cache,
                    );
                    if inline_surface_suffix(kind, local, frame.cursor, cache).is_none() {
                        continue;
                    }
                    structurally_complete = true;
                    if inline_suffix_frame_directions(frame).is_none() {
                        continue;
                    }
                    geometric_interpretation_count += 1;
                    if let Some(carrier) = inline_surface_suffix_carrier(kind, local, frame, cache)
                    {
                        *match carriers.get_mut(carrier_count) {
                            Some(value) => value,
                            None => return Ok(None),
                        } = Some(carrier);
                        carrier_count += 1;
                    }
                }
            }
            type26_minor_radius
                .saturate(explicit_count, scalar::MAX_INLINE_EXPLICIT_FRAME_CANDIDATES);
            if !structurally_complete || geometric_interpretation_count == 0 {
                continue;
            }
            let carrier = (carrier_count == geometric_interpretation_count)
                .then(|| carriers.first().copied().flatten())
                .flatten()
                .filter(|first| {
                    carriers[..carrier_count]
                        .iter()
                        .all(|candidate| *candidate == Some(*first))
                });
            let carrier = match inline_suffix_witness(kind, body, local_start, cache) {
                Some(witness) => inline_suffix_witness_agrees(
                    witness,
                    &carriers[..carrier_count],
                    geometric_interpretation_count,
                )
                .then_some(witness),
                None => carrier,
            };
            let layout = InlineSurfaceBody {
                rotation_frame: false,
                terminal_close: Some(terminal_close),
                matrix_frame: false,
                carrier: if withheld_cone_origin_start.is_some() {
                    None
                } else {
                    carrier
                },
                rotation_cylinder: false,
                type26_minor_radius,
                withheld_cone_origin_start,
            };
            merge_inline_layout(&mut sole_layout, &mut ambiguous_layout, &layout);
            if ambiguous_layout && kind != SurfaceKind::Cone {
                return Ok(None);
            }
        }
    }
    if discovery_saturated {
        if let Some(layout) = &mut sole_layout {
            layout.type26_minor_radius = InlineType26MinorRadius::Withheld;
        }
    }
    Ok(finish_inline_layout(sole_layout.as_ref(), ambiguous_layout))
}

/// Recover a complete legacy analytic envelope immediately before an inline
/// local-system suffix. The prefix is a separate bounded operand, so it is
/// useful only when its family agrees with the suffix and its placement is
/// independently complete.
fn inline_suffix_witness(
    kind: SurfaceKind,
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceCarrier> {
    let prefix_end = local_start.checked_sub(1)?;
    let prefix = body.get(..prefix_end)?;
    match kind {
        SurfaceKind::Cylinder => decode_11_10_13_cylinder_witness(prefix, cache)
            .or_else(|| cylinder_frame_readers::decode_held_axis_cylinder_frame(prefix, cache))
            .map(|frame| InlineSurfaceCarrier::Cylinder {
                frame,
                split_bounds: None,
            }),
        SurfaceKind::Cone => {
            decode_planar_envelope_cone_frame(prefix, cache).map(InlineSurfaceCarrier::Cone)
        }
        _ => None,
    }
}

/// Decode the placement witness preceding an inline cylinder suffix.
///
/// The `11 10 13` prefix stores a zero auxiliary slot, two transverse bounds,
/// the other transverse center coordinate, a model reference, a signed-half
/// marker, and a replay reference. The axial center coordinate is omitted and
/// is zero. The bounds identify the cylinder center and radius; the suffix
/// supplies the complete local-system frame and confirms the Z-axis family.
fn decode_11_10_13_cylinder_witness(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalCylinderFrame> {
    body.starts_with(&[0x11, 0x10, 0x13]).then_some(())?;
    let decode = |cursor| {
        let (value, next) = scalar::decode_in_surface_row_lane(body, cursor, cache)?;
        value.is_finite().then_some((value, next))
    };
    let (auxiliary, mut cursor) = decode(3)?;
    (auxiliary == 0.0).then_some(())?;
    let (first_bound, next) = decode(cursor)?;
    cursor = next;
    (body.get(cursor) == Some(&0x10)).then_some(())?;
    cursor += 1;
    let (center, next) = decode(cursor)?;
    cursor = next;
    let (second_bound, next) = decode(cursor)?;
    cursor = next;
    matches!(body.get(cursor), Some(0x19 | 0x32)).then_some(())?;
    let (_, next) = scalar::decode_model_reference_coordinate(body, cursor, cache)?;
    cursor = next;
    (body.get(cursor) == Some(&0x0e)).then_some(())?;
    cursor += 1;
    (body.get(cursor) == Some(&0xf7)).then_some(())?;
    let (_, cursor) = psb::reference_id(body, cursor + 1).ok()?;
    (cursor == body.len()).then_some(())?;

    let scale = [first_bound, second_bound, center]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    let radius = 0.5 * (first_bound - second_bound).abs();
    (radius > EPS_INLINE_WITNESS * scale).then_some(())?;
    PositionalCylinderFrame::new(
        [f64::midpoint(first_bound, second_bound), 0.0, center],
        [0.0, 0.0, 1.0],
        [(first_bound - second_bound).signum(), 0.0, 0.0],
        radius,
        None,
    )
}

fn inline_suffix_witness_agrees(
    witness: InlineSurfaceCarrier,
    candidates: &[Option<InlineSurfaceCarrier>],
    interpretation_count: usize,
) -> bool {
    if candidates.is_empty() || candidates.len() != interpretation_count {
        return false;
    }
    match witness {
        InlineSurfaceCarrier::Cylinder { frame: witness, .. } => {
            let matching = candidates
                .iter()
                .flatten()
                .filter(|candidate| {
                    let InlineSurfaceCarrier::Cylinder {
                        frame: candidate, ..
                    } = **candidate
                    else {
                        return false;
                    };
                    let axis_dot = witness
                        .frame()
                        .axis()
                        .into_iter()
                        .zip(candidate.frame().axis())
                        .map(|(left, right)| left * right)
                        .sum::<f64>();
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
        InlineSurfaceCarrier::Cone(witness) => candidates.iter().flatten().all(|candidate| {
            let InlineSurfaceCarrier::Cone(candidate) = *candidate else {
                return false;
            };
            let axis_dot = witness
                .frame()
                .axis()
                .into_iter()
                .zip(candidate.frame().axis())
                .map(|(left, right)| left * right)
                .sum::<f64>();
            inline_close(
                witness.half_angle.get().get(),
                candidate.half_angle.get().get(),
            ) && axis_dot.abs() >= 1.0 - EPS_INLINE_FRAME
        }),
        InlineSurfaceCarrier::Torus(_)
        | InlineSurfaceCarrier::CylinderBounds(_)
        | InlineSurfaceCarrier::Tabulated { .. }
        | InlineSurfaceCarrier::RuledArcZ(_) => false,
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
    cursor += 1;
    for value in &mut values[2..] {
        let (decoded, next) = decode_row_scalar(kind, body, cursor, cache)?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    let close = inline_surface_envelope_close(body, cursor)?;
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

fn inline_surface_envelope_close(body: &[u8], cursor: usize) -> Option<usize> {
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        return Some(cursor);
    }
    (body.get(cursor) == Some(&0xf7)).then_some(())?;
    let (_, close) = psb::reference_id(body, cursor + 1).ok()?;
    (body.get(close) == Some(&psb::token::COMPOUND_CLOSE)).then_some(close)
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
    let decode_v = |cursor| {
        if body.get(cursor) == Some(&0x18) {
            return Some((0.0, cursor + 1));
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
    let close = inline_surface_envelope_close(body, cursor)?;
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
        Some([0x00, 0x11, 0x13, ..]) => Some(cursor + 3),
        Some([0x11..=0x14 | 0x17 | 0x18 | 0x20, ..]) => Some(cursor + 1),
        _ => None,
    };
    let decode_coordinate = |cursor| {
        if body.get(cursor) == Some(&0x18) {
            return Some((0.0, cursor + 1));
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
            body.get(cursor..cursor.checked_add(7)?)?;
            cursor += 7;
            continue;
        }
        let (decoded, next) = decode_coordinate(cursor)?;
        *coordinate = Some(decoded);
        cursor = next;
    }
    let close = inline_surface_envelope_close(body, cursor)?;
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
    let close = inline_surface_envelope_close(body, cursor)?;
    Some(InlineSurfaceEnvelope {
        axial: [bounds[0], bounds[2]],
        corners: corners.map(|corner| corner.map(Some)),
        close,
    })
}

/// Resolve one inline local-system image to the complete frames it can carry.
///
/// A compact image states the direction triples only, so each decode of the
/// separate origin operand that follows it gives one complete frame. An
/// explicit image is already complete and gives exactly one. Every downstream
/// reader takes a complete frame, so the compact form cannot reach one.
/// A frame candidate before the separate compact origin has been admitted.
/// Explicit candidates carry the raw view of an admitted finite frame.
#[derive(Clone, Copy)]
struct ResolvedInlineLocalSystemFrame {
    values: [f64; 12],
    cursor: usize,
}

fn inline_resolved_frames(
    ctx: &DecodeContext<'_>,
    local: &[u8],
    prefix: scalar::InlineNonPlaneLocalSystemPrefix,
    cache: &scalar::ScalarCache,
) -> Result<impl Iterator<Item = ResolvedInlineLocalSystemFrame>, CodecError> {
    let compact = match prefix {
        scalar::InlineNonPlaneLocalSystemPrefix::Compact(frame) => Some(frame),
        scalar::InlineNonPlaneLocalSystemPrefix::Explicit(_) => None,
    };
    let explicit = match prefix {
        scalar::InlineNonPlaneLocalSystemPrefix::Explicit(frame) => Some(frame),
        scalar::InlineNonPlaneLocalSystemPrefix::Compact(_) => None,
    };
    let compact_origins = match compact {
        Some(frame) => Some((
            frame,
            scalar::decode_inline_non_plane_origin_prefix(
                ctx,
                local,
                frame.cursor,
                frame.values.get()[8],
                cache,
            )?,
        )),
        None => None,
    };
    Ok(compact_origins
        .into_iter()
        .flat_map(|(frame, origins)| {
            origins.map(move |(origin, cursor)| {
                let mut values = frame.values.get();
                values[9..12].copy_from_slice(&origin);
                ResolvedInlineLocalSystemFrame { values, cursor }
            })
        })
        .chain(
            explicit
                .into_iter()
                .map(|frame| ResolvedInlineLocalSystemFrame {
                    values: frame.values.get(),
                    cursor: frame.cursor,
                }),
        ))
}

fn inline_surface_carrier(
    kind: SurfaceKind,
    envelope: InlineSurfaceEnvelope,
    local: &[u8],
    prefix: ResolvedInlineLocalSystemFrame,
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceCarrier> {
    let (suffix, _) = inline_surface_suffix(kind, local, prefix.cursor, cache)?;

    let (axis_index, reference_direction) = inline_frame_directions(prefix)?;
    let axis_index = witnessed_inline_axis_index(envelope, axis_index)?;
    let [.., stored_origin] = local_system_lanes(prefix.values);
    let stored_axis_sense = prefix.values[6 + axis_index];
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

fn inline_surface_suffix(
    kind: SurfaceKind,
    local: &[u8],
    cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 2], usize)> {
    let (values, end) = decode_inline_surface_suffix_at(kind, local, cursor, cache)?;
    (end == local.len()).then_some((values, end))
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
    local: &[u8],
    prefix: ResolvedInlineLocalSystemFrame,
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceCarrier> {
    let (suffix, _) = inline_surface_suffix(kind, local, prefix.cursor, cache)?;
    let (axis, ref_direction) = inline_suffix_frame_directions(prefix)?;
    let [.., origin] = local_system_lanes(prefix.values);
    origin.into_iter().all(f64::is_finite).then_some(())?;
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

fn inline_vector_norm(vector: [f64; 3]) -> f64 {
    vector
        .into_iter()
        .map(|component| component * component)
        .sum::<f64>()
        .sqrt()
}

/// The unit first direction, the stored axis, and the axis length of a prefix
/// whose three stored directions are orthonormal.
fn orthonormal_inline_frame(
    prefix: ResolvedInlineLocalSystemFrame,
) -> Option<([f64; 3], [f64; 3], f64)> {
    let [first, second, stored_axis, _] = local_system_lanes(prefix.values);
    let first_norm = inline_vector_norm(first);
    let second_norm = inline_vector_norm(second);
    let axis_norm = inline_vector_norm(stored_axis);
    let direction_scale = first_norm.max(second_norm).max(axis_norm).max(1.0);
    let close_unit = |value: f64| (value - 1.0).abs() <= EPS_INLINE_FRAME;
    (close_unit(first_norm) && close_unit(second_norm) && close_unit(axis_norm)).then_some(())?;
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left.into_iter()
            .zip(right)
            .map(|(left, right)| left * right)
            .sum::<f64>()
    };
    (dot(first, second).abs() <= EPS_INLINE_FRAME * direction_scale
        && dot(first, stored_axis).abs() <= EPS_INLINE_FRAME * direction_scale
        && dot(second, stored_axis).abs() <= EPS_INLINE_FRAME * direction_scale)
        .then_some(())?;
    Some((
        first.map(|value| value / first_norm),
        stored_axis,
        axis_norm,
    ))
}

fn inline_suffix_frame_directions(
    prefix: ResolvedInlineLocalSystemFrame,
) -> Option<([f64; 3], [f64; 3])> {
    let (reference_direction, stored_axis, axis_norm) = orthonormal_inline_frame(prefix)?;
    let axis = stored_axis.map(|value| value / axis_norm);
    Some((axis, reference_direction))
}

/// Recover the frame axis coordinate and the reference direction of a complete
/// inline local system.
///
/// The axis coordinate is the one model axis the stored axis direction lies
/// along; a stored axis that names no single coordinate has no reading here.
fn inline_frame_directions(prefix: ResolvedInlineLocalSystemFrame) -> Option<(usize, [f64; 3])> {
    let (first, stored_axis, _) = orthonormal_inline_frame(prefix)?;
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
    let reference_norm = inline_vector_norm(reference_direction);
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
                    // An oblique trim can extend one outline corner beyond the
                    // stored axial interval. The other endpoint still anchors
                    // the signed local axis to the model-space outline.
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

pub(crate) fn parameter_records_for_rows(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    parameter_records_for_rows_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        rows,
        losses,
    )
}

pub(crate) fn parameter_records_for_rows_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceParameterRecord>, CodecError> {
    let bounds = complete_surface_array_bounds_for_rows(payload, rows);
    let mut headers = Vec::<(SurfaceRow, usize)>::new();
    for row in rows {
        let Some(body_start) = positional_body_start(payload, row) else {
            continue;
        };
        if headers
            .last()
            .is_some_and(|(_, previous_body_start)| row.offset < *previous_body_start)
        {
            continue;
        }
        headers.push((row.clone(), body_start));
    }
    let prototypes = if rows.iter().any(|row| row.kind == SurfaceKind::Cylinder) {
        named_cylinder_prototype_records(
            ctx,
            payload,
            &mut crate::lane_refusal::LaneRefusals::new(),
        )?
    } else {
        Vec::new()
    };
    let mut records = Vec::new();
    let mut spline_replays = SplineReplayPrototypes::default();
    let mut fillet_point_count: Option<usize> = None;
    for (index, (row, body_start)) in headers.iter().enumerate() {
        let next_row = headers
            .get(index + 1)
            .map_or(payload.len(), |(next, _)| next.offset);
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
                body_end = body_start + relative;
                boundary = SurfaceBodyBoundary::NamedRecord;
                (carrier, Some(body_end))
            } else if let Some((carrier, relative_end)) = fillet::decode_positional_fillet_body(
                &payload[*body_start..body_end],
                fillet_point_count,
            ) {
                fillet_point_count = Some(carrier.params.len());
                (Some(carrier), Some(body_start + relative_end))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let positional_spline_close = if fillet_body_end.is_some() {
            None
        } else if let Some(prototype) =
            associated_spline_replay_prototype(ctx, payload, rows, row, &mut spline_replays)?
        {
            positional_spline_replay_body_end(payload, prototype, *body_start, body_end, cache)?
        } else {
            None
        };
        let inline = if fillet_body_end.is_none() && positional_spline_close.is_none() {
            inline_surface_body(ctx, row.kind, &payload[*body_start..body_end], cache)?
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
        if let Some(close) = fillet_body_end {
            body_end = close;
            if named_boundary.is_none() {
                boundary = SurfaceBodyBoundary::CompoundClose;
            }
        } else if let Some(close) = positional_spline_close {
            body_end = close;
            boundary = SurfaceBodyBoundary::CompoundClose;
        } else if let Some(layout) = inline {
            if let Some(close) = layout.terminal_close {
                body_end = body_start + close;
                boundary = SurfaceBodyBoundary::CompoundClose;
            } else if matches!(layout.carrier, Some(InlineSurfaceCarrier::RuledArcZ(_))) {
                if let Some(relative) =
                    named_record_boundary(row.kind, &payload[*body_start..body_end], cache)
                {
                    body_end = body_start + relative;
                    boundary = SurfaceBodyBoundary::NamedRecord;
                }
            }
        } else {
            if let Some(relative) = surface_body_compound_close(
                ctx,
                row.kind,
                &payload[*body_start..body_end],
                cache,
                losses,
            )? {
                body_end = body_start + relative;
                boundary = SurfaceBodyBoundary::CompoundClose;
            }
            if let Some(relative) =
                named_record_boundary(row.kind, &payload[*body_start..body_end], cache)
            {
                body_end = body_start + relative;
                boundary = SurfaceBodyBoundary::NamedRecord;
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
        if inline.is_some_and(|layout| layout.rotation_cylinder && layout.carrier.is_none()) {
            losses.push(crate::loss::CreoLossCode::CylinderRotationEnvelopeUnresolved.note(format!(
                "Cylinder {} at byte {} has a complete signed frame and radius that conflict with its envelope; its compounds remain native",
                row.id, row.offset
            )));
        }
        let carrier = match row.kind {
            SurfaceKind::Cylinder => {
                let complete_rotation = inline.is_some_and(|layout| {
                    layout.rotation_frame
                        && matches!(layout.carrier, Some(InlineSurfaceCarrier::Cylinder { frame, .. }) if frame.parameter_bounds().is_some())
                });
                let matrix_named = (!complete_rotation)
                    .then(|| {
                        cylinder_frame_readers::named_rotation_cylinder_frame(
                            row,
                            &record,
                            rows,
                            &prototypes,
                            &bounds,
                            cache,
                        )
                    })
                    .flatten();
                let revolution_named = (!complete_rotation)
                    .then(|| {
                        revolution::named_frame(row, &record, rows, &prototypes, &bounds, cache)
                    })
                    .flatten();
                // Both productions read the same frame: the matrix reader
                // (exact coordinate axis) and the revolution reader (complete
                // rotation with an agreeing angular envelope). A frame either
                // admits is admitted; a recognized frame neither admits is
                // refused with the loss of each production that recognized it.
                let matrix_recognized = matrix_named.is_some();
                let matrix_frame =
                    matrix_named.and_then(cylinder_frame_readers::CylinderRotationFrame::frame);
                let revolution_frame =
                    revolution_named.and_then(|(admission, _)| admission.frame());
                let named = (matrix_recognized || revolution_named.is_some())
                    .then_some(revolution_frame.or(matrix_frame));
                let revolution_refused = refused_rotation_inline
                    || (revolution_named.is_some()
                        && revolution_frame.is_none()
                        && matrix_frame.is_none())
                    || inline
                        .is_some_and(|layout| layout.rotation_frame && layout.carrier.is_none());
                let matrix_refused = (matrix_recognized
                    && matrix_frame.is_none()
                    && revolution_frame.is_none())
                    || inline.is_some_and(|layout| layout.matrix_frame && layout.carrier.is_none());
                let refused = revolution_refused || matrix_refused;
                if matrix_refused {
                    losses.push(crate::loss::CreoLossCode::CylinderRotationFrameUnresolved.note(format!(
                        "Cylinder {} at payload byte {} has a rotation frame that conflicts with its bounded envelope; its source remains native", row.id, row.offset,
                    )));
                }
                if refused {
                    record.carrier = SurfaceParameterCarrier::RotationCylinderRefused;
                }
                if revolution_refused {
                    losses.push(crate::loss::CreoLossCode::RevolutionCarrierUnresolved.note(format!("Cylinder {} at byte {} requires an agreeing complete rotation field, positive radius, and bounded envelope; its source remains native", row.id,row.offset)));
                }
                let frame = match (refused, named, inline_carrier) {
                    (true, _, _) => None,
                    (_, Some(frame), _) => frame,
                    (_, _, Some(InlineSurfaceCarrier::Cylinder { frame, .. })) => Some(frame),
                    _ if inline
                        .is_some_and(|layout| layout.matrix_frame || layout.rotation_cylinder) =>
                    {
                        None
                    }
                    _ => cylinder_frame_readers::decode_positional_cylinder_frame(
                        &record.body,
                        cache,
                    )
                    .or_else(|| record.type24_round_frame(cache)),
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
                _ if inline.is_some() => None,
                _ => decode_positional_cone_frame(&record.body, cache)
                    .map(InlineSurfaceCarrier::Cone),
            },
            SurfaceKind::TorusOrSphere => match inline_carrier {
                Some(InlineSurfaceCarrier::Torus(frame)) => {
                    Some(InlineSurfaceCarrier::Torus(frame))
                }
                _ => decode_positional_torus_frame(&record.body, cache)
                    .map(InlineSurfaceCarrier::Torus),
            },
            SurfaceKind::Extrusion(variant) => match inline_carrier {
                Some(InlineSurfaceCarrier::RuledArcZ(frame)) => {
                    Some(InlineSurfaceCarrier::RuledArcZ(frame))
                }
                _ => decode_tabulated_cylinder_frame(&record.body, cache)
                    .map(|(frame, _)| InlineSurfaceCarrier::Tabulated { variant, frame }),
            },
            SurfaceKind::Plane | SurfaceKind::Spline | SurfaceKind::Fillet => None,
        };
        if let Some(suffix_start) = inline.and_then(|layout| layout.withheld_cone_origin_start) {
            record.carrier = SurfaceParameterCarrier::WithheldConeOrigin { suffix_start };
        } else if let Some(carrier) = carrier {
            record.carrier = SurfaceParameterCarrier::Resolved(carrier);
        } else if let Some(fillet_carrier) = fillet_carrier {
            record.carrier = SurfaceParameterCarrier::ResolvedFillet(Box::new(fillet_carrier));
        }
        records.push(record);
    }
    Ok(records)
}

/// Decode complete positional surface contour chains from the visible
/// `srf_array` namespace. Framing a plane body can stop a local-system search
/// at a work cap; its loss goes to `losses`.
#[cfg(test)]
pub(crate) fn contour_records_with_losses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceContourRecord>, CodecError> {
    contour_records_for_rows(ctx, payload, &rows(payload), losses)
}

#[cfg(test)]
pub(crate) fn contour_records(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Vec<SurfaceContourRecord>, CodecError> {
    contour_records_with_losses(ctx, payload, &mut Vec::new())
}

#[cfg(test)]
pub(crate) fn contour_records_for_rows(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceContourRecord>, CodecError> {
    contour_records_for_rows_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        rows,
        losses,
    )
}

pub(crate) fn contour_records_for_rows_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceContourRecord>, CodecError> {
    let mut frames = Vec::new();
    for frame in surface_array_frames(payload) {
        frames.push(frame);
    }
    let mut records = Vec::new();
    let mut spline_replays = SplineReplayPrototypes::default();
    for (index, row) in rows.iter().enumerate() {
        let frame_end = frames
            .iter()
            .find(|frame| row.offset >= frame.start && row.offset < frame.end)
            .map_or(payload.len(), |frame| frame.end);
        let row_end = rows
            .get(index + 1)
            .filter(|next| next.offset < frame_end)
            .map_or(frame_end, |next| next.offset);
        let Some(body_start) = positional_body_start(payload, row) else {
            continue;
        };
        if body_start >= row_end {
            continue;
        }
        let positional_spline_close = if let Some(prototype) =
            associated_spline_replay_prototype(ctx, payload, rows, row, &mut spline_replays)?
        {
            positional_spline_replay_body_end(payload, prototype, body_start, row_end, cache)?
        } else {
            None
        };
        let contour_start = if let Some(close) = positional_spline_close {
            close.checked_add(1)
        } else if let Some(layout) =
            inline_surface_body(ctx, row.kind, &payload[body_start..row_end], cache)?
        {
            let Some(contour_start) = layout
                .terminal_close
                .and_then(|close| body_start.checked_add(close))
                .and_then(|close| close.checked_add(1))
            else {
                continue;
            };
            Some(contour_start)
        } else {
            let Some(envelope_close) = surface_body_compound_close(
                ctx,
                row.kind,
                &payload[body_start..row_end],
                cache,
                losses,
            )?
            .map(|relative| body_start + relative) else {
                continue;
            };
            let Some(local_system_start) = envelope_close.checked_add(1) else {
                continue;
            };
            let Some(local_system_close) =
                first_compound_close(payload, local_system_start, row_end)
            else {
                continue;
            };
            let Some(contour_start) = local_system_close.checked_add(1) else {
                continue;
            };
            Some(contour_start)
        };
        let Some(contour_start) = contour_start else {
            continue;
        };
        let Some(chain) = parse_surface_contour_chain(payload, contour_start, row_end, row, cache)?
        else {
            continue;
        };
        records.extend(chain);
    }
    records.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(records)
}

fn parse_surface_contour_chain(
    payload: &[u8],
    start: usize,
    end: usize,
    row: &SurfaceRow,
    cache: &scalar::ScalarCache,
) -> Result<Option<Vec<SurfaceContourRecord>>, CodecError> {
    let mut cursor = start;
    let mut chain = Vec::new();
    loop {
        let contour_start = cursor;
        if cursor.checked_add(2).is_none_or(|next| next > end) {
            return Ok(None);
        }
        let Some(head) = payload.get(cursor..cursor + 2) else {
            return Ok(None);
        };
        if !(0x80..=0xbf).contains(&head[0]) {
            return Ok(None);
        }
        let (curve_header_id, after_head) = compact_int(payload, cursor);
        if after_head != cursor + 2 || curve_header_id == 0 {
            return Ok(None);
        }
        let Some(&trv) = payload.get(after_head) else {
            return Ok(None);
        };
        if !matches!(trv, 0x00..=0x03 | 0xf6) {
            return Ok(None);
        }
        let envelope_offset = after_head + 1;
        let mut parameter_envelope = [None; 4];
        cursor = envelope_offset;
        for value in &mut parameter_envelope {
            let Some((decoded, next)) =
                decode_surface_contour_envelope_scalar(payload, cursor, cache)
            else {
                return Ok(None);
            };
            if next > end || decoded.is_some_and(|value| !value.is_finite()) {
                return Ok(None);
            }
            *value = decoded;
            cursor = next;
        }
        let Some(&close) = payload.get(cursor) else {
            return Ok(None);
        };
        if !matches!(close, psb::token::COMPOUND_CLOSE | 0xe1) {
            return Ok(None);
        }
        cursor += 1;
        let contour_end = cursor;
        let terminal = close == 0xe1;
        let separator_reference =
            if !terminal && payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Ok((reference, next)) = psb::reference_id(payload, cursor + 1) else {
                    return Ok(None);
                };
                if next > end {
                    return Ok(None);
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
            return Ok(Some(chain));
        }
        if cursor >= end {
            return Ok(None);
        }
    }
}

fn decode_surface_contour_envelope_scalar(
    payload: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(Option<f64>, usize)> {
    if payload.get(offset) == Some(&0x34) {
        payload
            .get(offset..offset.checked_add(3)?)
            .map(|_| (None, offset + 3))
    } else {
        scalar::decode_in_surface_row_lane(payload, offset, cache)
            .map(|(value, next)| (Some(value), next))
    }
}

fn decode_positional_torus_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalTorusFrame> {
    let mut candidate = None;
    for (offset, byte) in body.iter().enumerate() {
        if *byte != psb::token::COMPOUND_CLOSE {
            continue;
        }
        let Some(frame) = decode_positional_torus_after_envelope(body, offset + 1, cache) else {
            continue;
        };
        if candidate.is_some_and(|existing| existing != frame) {
            return None;
        }
        candidate = Some(frame);
    }
    candidate
}

fn decode_positional_torus_after_envelope(
    body: &[u8],
    local_start: usize,
    cache: &scalar::ScalarCache,
) -> Option<PositionalTorusFrame> {
    let local = body.get(local_start..)?;
    let (slots, frame_end) = scalar::decode_positional_torus_local_system_prefix(local, cache)
        .or_else(|| scalar::decode_cylinder_rotation_prefix(local, cache))?;
    let cursor = local_start.checked_add(frame_end)?;
    let (major_radius, next) = scalar::decode_type26_radius_slot(body, cursor, cache)?;
    let (minor_radius, end) = scalar::decode_type26_radius_slot(body, next, cache)?;
    (end == body.len()
        && major_radius.is_finite()
        && major_radius >= 0.0
        && minor_radius.is_finite()
        && minor_radius > 0.0)
        .then_some(())?;

    let slots = slots.get();
    let [ref_x, transverse_x, axis_x, ref_y, transverse_y, axis_y, ref_z, transverse_z, axis_z, origin_x, origin_y, origin_z] =
        slots;
    let origin = [origin_x, origin_y, origin_z];
    let ref_direction = [ref_x, ref_y, ref_z];
    let transverse = [transverse_x, transverse_y, transverse_z];
    let stored_axis = [axis_x, axis_y, axis_z];
    let norms = [ref_direction, transverse, stored_axis].map(|vector| {
        vector
            .into_iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt()
    });
    let scale = norms.into_iter().fold(1.0, f64::max);
    if norms
        .into_iter()
        .any(|norm| !norm.is_finite() || norm <= EPS_SURFACE_NONZERO)
        || norms
            .into_iter()
            .any(|norm| (norm - norms[0]).abs() > EPS_FRAME_AGREEMENT * scale)
    {
        return None;
    }
    let unit = |vector: [f64; 3]| vector.map(|value| value / norms[0]);
    let ref_direction = unit(ref_direction);
    let transverse = unit(transverse);
    let stored_axis = unit(stored_axis);
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    if dot(ref_direction, transverse).abs() > EPS_TORUS_FRAME_COLUMN_DOT
        || dot(ref_direction, stored_axis).abs() > EPS_TORUS_FRAME_COLUMN_DOT
        || dot(transverse, stored_axis).abs() > EPS_TORUS_FRAME_COLUMN_DOT
    {
        return None;
    }
    let cross = [
        ref_direction[1] * transverse[2] - ref_direction[2] * transverse[1],
        ref_direction[2] * transverse[0] - ref_direction[0] * transverse[2],
        ref_direction[0] * transverse[1] - ref_direction[1] * transverse[0],
    ];
    if (0..3).any(|axis| (cross[axis] - stored_axis[axis]).abs() > EPS_FRAME_AGREEMENT) {
        return None;
    }
    PositionalTorusFrame::new(
        origin,
        stored_axis,
        ref_direction,
        major_radius,
        minor_radius,
    )
}

fn support_apex_cone_operands<'a>(
    body: &'a [u8],
    cache: &'a scalar::ScalarCache,
) -> impl Iterator<Item = SupportApexConeOperand> + 'a {
    (0..body.len()).filter_map(move |start| {
        let (value, end) = scalar::decode_positive_dict(body, start)?;
        let value = ApexConeHalfAngle::new(value)?;
        (end == body.len() || body.get(end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
        let (frame, support_start, reference_start, reference_end) =
            decode_support_apex_cone_layout(&body[..start], value, cache)?;
        (support_start == 0 || body.get(support_start - 1) == Some(&psb::token::COMPOUND_CLOSE))
            .then_some(())?;
        Some(SupportApexConeOperand {
            frame,
            start: support_start,
            reference_start,
            reference_end,
            angle: ConeHalfAngleLayout { value, start, end },
        })
    })
}

fn bounded_support_apex_cone_operands(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Vec<SupportApexConeOperand> {
    let candidates = support_apex_cone_operands(body, cache).collect::<Vec<_>>();
    let operands = candidates
        .iter()
        .copied()
        .filter(|operand| {
            operand.start.checked_sub(1).is_none_or(|anchor| {
                !candidates.iter().any(|owner| {
                    owner.start < operand.start && owner.scalar_end_at(anchor).is_some()
                })
            })
        })
        .collect::<Vec<_>>();
    let named_boundary = (0..body.len())
        .find(|offset| {
            named_record_length(body, *offset).is_some()
                && !operands
                    .iter()
                    .any(|operand| operand.scalar_end_at(*offset).is_some())
        })
        .unwrap_or(body.len());
    operands
        .into_iter()
        .take_while(|operand| operand.angle.end <= named_boundary)
        .collect()
}

fn cone_operand_components(frame: PositionalConeFrame) -> [f64; 10] {
    let [ox, oy, oz] = frame.frame().origin();
    let [ax, ay, az] = frame.frame().axis();
    let [rx, ry, rz] = frame.frame().ref_direction();
    [
        ox,
        oy,
        oz,
        ax,
        ay,
        az,
        rx,
        ry,
        rz,
        frame.half_angle().get().get(),
    ]
}

fn unresolved_compact_cone_origin(
    local: &[u8],
    prefix: scalar::InlineNonPlaneLocalSystemPrefix,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    let scalar::InlineNonPlaneLocalSystemPrefix::Compact(frame) = prefix else {
        return None;
    };
    let origin = local.get(frame.cursor..)?;
    if !matches!(origin, [0x18, 0x19 | 0x32, ..]) {
        return None;
    }
    let (value, end) = scalar::decode_in_surface_row_lane(origin, 1 + 8, cache)?;
    (value.is_finite() && end == 1 + 8 + 3).then_some(())?;
    let cursor = frame.cursor.checked_add(end)?;
    let (suffix, _) = decode_inline_surface_suffix_at(SurfaceKind::Cone, local, cursor, cache)?;
    ApexConeHalfAngle::new(suffix[0])?;
    Some(cursor)
}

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
    let reverse_axes = signed_half_angle < 0.0;
    let reference = crate::vecmath::normalize([slots[0], slots[3], slots[6]])?.map(|value| {
        if reverse_axes {
            -value
        } else {
            value
        }
    });
    let transverse = crate::vecmath::normalize([slots[1], slots[4], slots[7]])?.map(|value| {
        if reverse_axes {
            -value
        } else {
            value
        }
    });
    let axis = crate::vecmath::normalize([slots[2], slots[5], slots[8]])?;
    let dot = crate::vecmath::dot;
    (dot(reference, transverse).abs() <= EPS_SURFACE_AGREEMENT
        && dot(reference, axis).abs() <= EPS_SURFACE_AGREEMENT
        && dot(transverse, axis).abs() <= EPS_SURFACE_AGREEMENT
        && dot(crate::vecmath::cross(reference, transverse), axis) >= 1.0 - EPS_SURFACE_AGREEMENT)
        .then_some(())?;
    PositionalConeFrame::new(
        [slots[9], slots[10], slots[11]],
        axis,
        reference,
        half_angle,
    )
}

fn compact_cone_local_slots(body: &[u8], cache: &scalar::ScalarCache) -> Option<[f64; 12]> {
    if let Some(slots) = scalar::axis_unit_matrix_slots(body, cache) {
        return Some(slots.get());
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
    let mut frames = Vec::new();
    for start in 0..body.len() {
        let Some((signed_half_angle, angle_end)) = decode_cone_half_angle_scalar(body, start)
        else {
            continue;
        };
        if angle_end != body.len() || signed_half_angle >= 0.0 {
            continue;
        }
        for slot_start in 0..start {
            let Some(slots) = compact_cone_local_slots(&body[slot_start..start], cache) else {
                continue;
            };
            if let Some(frame) = cone_frame_from_local_slots(slots, signed_half_angle) {
                if !frames.contains(&frame) {
                    frames.push(frame);
                }
            }
        }
    }
    let mut frames = frames.into_iter();
    let frame = frames.next()?;
    frames.next().is_none().then_some(frame)
}

fn compact_cone_body_end(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    for start in 0..body.len() {
        let Some((signed_half_angle, angle_end)) = decode_cone_half_angle_scalar(body, start)
        else {
            continue;
        };
        if signed_half_angle >= 0.0 || body.get(angle_end) != Some(&psb::token::COMPOUND_CLOSE) {
            continue;
        }
        for slot_start in 0..start {
            let Some(slots) = compact_cone_local_slots(&body[slot_start..start], cache) else {
                continue;
            };
            if cone_frame_from_local_slots(slots, signed_half_angle).is_some() {
                return Some(angle_end);
            }
        }
    }
    None
}

fn decode_positional_cone_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<PositionalConeFrame> {
    let mut support_operands = bounded_support_apex_cone_operands(body, cache).into_iter();
    let Some(first_support) = support_operands.next() else {
        return decode_planar_envelope_cone_frame(body, cache)
            .or_else(|| decode_compact_matrix_cone_frame(body, cache));
    };
    let planar = (0..=body.len())
        .filter(|end| *end == body.len() || body.get(*end) == Some(&psb::token::COMPOUND_CLOSE))
        .filter_map(|end| decode_planar_envelope_cone_frame(&body[..end], cache));
    let mut candidates = planar
        .chain(std::iter::once(first_support.frame))
        .chain(support_operands.map(|operand| operand.frame));
    let candidate = candidates.next()?;
    let mut lower = cone_operand_components(candidate);
    let mut upper = lower;
    for frame in candidates {
        for (index, value) in cone_operand_components(frame).into_iter().enumerate() {
            lower[index] = lower[index].min(value);
            upper[index] = upper[index].max(value);
            let tolerance = match index {
                0..=2 => EPS_CONE_OPERAND_POSITION,
                3..=8 => EPS_CONE_OPERAND_DIRECTION,
                _ => EPS_CONE_OPERAND_ANGLE,
            };
            if upper[index] - lower[index] > tolerance {
                return None;
            }
        }
    }
    Some(candidate)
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
    cursor += 1;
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
        cursor += 1;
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

fn decode_support_apex_cone_frame(
    body: &[u8],
    half_angle: ApexConeHalfAngle,
    cache: &scalar::ScalarCache,
) -> Option<PositionalConeFrame> {
    decode_support_apex_cone_layout(body, half_angle, cache).map(|(frame, _, _, _)| frame)
}

fn decode_support_apex_cone_layout(
    body: &[u8],
    half_angle: ApexConeHalfAngle,
    cache: &scalar::ScalarCache,
) -> Option<(PositionalConeFrame, usize, usize, usize)> {
    // resource-cap: MAX_SUPPORT_FRAME_BYTES = 1
    const MAX_SUPPORT_FRAME_BYTES: usize = 12 * 9;

    let mut reference_candidates = (0..body.len()).filter_map(|start| {
        matches!(body.get(start), Some(0x19 | 0x32)).then_some(())?;
        let (_, end) = scalar::decode_model_reference_coordinate(body, start, cache)?;
        (end + 3 == body.len()).then_some(start)
    });
    let reference_start = reference_candidates.next()?;
    reference_candidates.next().is_none().then_some(())?;
    let mut apex_candidates = (0..reference_start).filter_map(|start| {
        let (apex, end) = scalar::decode_in_surface_row_lane(body, start, cache)?;
        (end == reference_start && apex.is_finite()).then_some((apex, start))
    });
    let (apex_coordinate, apex_start) = apex_candidates.next()?;
    apex_candidates.next().is_none().then_some(())?;
    // Twelve scalar slots each consume at most nine bytes in this lane.

    let mut sole_slots = None;
    for start in 0..apex_start {
        let prefix = body.get(start..apex_start)?;
        if prefix.len() > MAX_SUPPORT_FRAME_BYTES - 3 {
            continue;
        }
        let mut frame = [0; MAX_SUPPORT_FRAME_BYTES];
        frame[..prefix.len()].copy_from_slice(prefix);
        frame[prefix.len()..prefix.len() + 3].copy_from_slice(&[0x18, 0x18, 0x18]);
        let Some(slots) =
            scalar::decode_positional_plane_local_system_slots(&frame[..prefix.len() + 3], cache)
                .map(cadmpeg_ir::units::FiniteVector::get)
                .filter(|slots| slots[9..12] == [0.0, 0.0, 0.0])
        else {
            continue;
        };
        if sole_slots.replace((slots, start)).is_some() {
            return None;
        }
    }
    let (slots, support_start) = sole_slots?;
    let [first, _, second, _] = local_system_lanes(slots);
    let normalize = |vector: [f64; 3]| {
        let magnitude = vector.iter().map(|value| value * value).sum::<f64>().sqrt();
        (magnitude.is_finite() && magnitude > 0.0).then(|| vector.map(|value| value / magnitude))
    };
    let first = normalize(first)?;
    let second = normalize(second)?;
    (first
        .iter()
        .zip(second)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        .abs()
        <= EPS_SUPPORT_ORTHOGONALITY)
        .then_some(())?;
    let cross = [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ];
    let mut axis = normalize(cross)?;
    let mut axis_indices = axis
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (value.abs() >= 1.0 - EPS_AXIS_ALIGNMENT).then_some(index));
    let axis_index = axis_indices.next()?;
    axis_indices.next().is_none().then_some(())?;
    let mut apex = [0.0; 3];
    apex[axis_index] = apex_coordinate;
    (apex_coordinate.abs() > EPS_SURFACE_NONZERO).then_some(())?;
    if axis[axis_index] * apex_coordinate > 0.0 {
        axis = axis.map(|value| -value);
    }
    Some((
        PositionalConeFrame::new(apex, axis, second.map(|value| -value), half_angle)?,
        support_start,
        reference_start,
        body.len().checked_sub(3)?,
    ))
}

/// Decode a named cone prototype whose local-system body carries the complete
/// support-apex suffix and whose half-angle is a single scalar field.
pub(crate) fn prototype_cone_frame(record: &SurfacePrototypeRecord) -> Option<PositionalConeFrame> {
    (record.family == SurfacePrototypeFamily::Cone).then_some(())?;
    let local_system = record.field("local_sys")?;
    local_system
        .body
        .starts_with(&[0xf9, 0x04, 0x03])
        .then_some(())?;
    let SurfaceNamedValue::ScalarSequence(angles) = &record.field("half_angle")?.value else {
        return None;
    };
    let [half_angle] = angles.as_slice() else {
        return None;
    };
    let signed_half_angle = *half_angle;
    let half_angle = ApexConeHalfAngle::new(signed_half_angle.abs())?;
    let reverse_reference = signed_half_angle < 0.0;
    if let Some(frame) = decode_support_apex_cone_frame(
        &local_system.body[3..],
        half_angle,
        &scalar::ScalarCache::default(),
    ) {
        if !reverse_reference {
            return Some(frame);
        }
        return PositionalConeFrame::new(
            frame.frame().origin(),
            frame.frame().axis(),
            frame.frame().ref_direction().map(|value| -value),
            frame.half_angle(),
        );
    }
    let SurfaceNamedValue::ScalarArray(array) = &local_system.value else {
        return None;
    };
    (array.dimensions() == 4 && array.count() == 3).then_some(())?;
    let values: &[Option<f64>; 12] = array.values().try_into().ok()?;
    let mut slots = [0.0; 12];
    for (slot, value) in slots.iter_mut().zip(values) {
        *slot = (*value)?;
    }
    let reference = crate::vecmath::normalize([slots[0], slots[3], slots[6]])?.map(|value| {
        if reverse_reference {
            -value
        } else {
            value
        }
    });
    let transverse = crate::vecmath::normalize([slots[1], slots[4], slots[7]])?.map(|value| {
        if reverse_reference {
            -value
        } else {
            value
        }
    });
    let axis = crate::vecmath::normalize([slots[2], slots[5], slots[8]])?;
    let dot = crate::vecmath::dot;
    (dot(reference, transverse).abs() <= EPS_SURFACE_AGREEMENT
        && dot(reference, axis).abs() <= EPS_SURFACE_AGREEMENT
        && dot(transverse, axis).abs() <= EPS_SURFACE_AGREEMENT
        && dot(crate::vecmath::cross(reference, transverse), axis) >= 1.0 - EPS_SURFACE_AGREEMENT)
        .then_some(())?;
    PositionalConeFrame::new(
        [slots[9], slots[10], slots[11]],
        axis,
        reference,
        half_angle,
    )
}

pub(crate) fn decode_tabulated_cylinder_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(TabulatedCylinderFrame, usize)> {
    const FRAME_MARKER: &[u8] = &[0x00, 0x0c, 0x9a];
    let marker = find(body, FRAME_MARKER, 0)?;
    let mut cursor = marker + FRAME_MARKER.len();
    let mut values = [0.0; 6];
    let mut prefixes = [0; 6];
    for slot in 0..6 {
        prefixes[slot] = *body.get(cursor)?;
        let (value, next) = if matches!(slot, 1 | 4) && body.get(cursor) == Some(&0x18) {
            (0.0, cursor + 1)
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
    let tail = body.get(offset + 1..offset + 7)?;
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
    partners.next().is_none().then_some((value, offset + 7))
}

/// Decode the cubic curve replay owned by the preceding positional
/// `geom_type = 2c` tabulated-cylinder row.
pub(crate) fn tabulated_cylinder_curve_replays(
    payload: &[u8],
) -> Vec<TabulatedCylinderCurveReplay> {
    const SIGNATURE: &[u8] = &[
        0x13, 0xe2, 0x01, 0x00, 0x03, 0x18, 0xe6, 0x0f, 0xe6, 0xf8, 0x04, 0xf7,
    ];
    let cache = scalar::ScalarCache::from_section(payload);
    let surface_rows = rows(payload);
    let mut signatures = Vec::new();
    let mut search = 0;
    while let Some(offset) = find(payload, SIGNATURE, search) {
        signatures.push(offset);
        search = offset + SIGNATURE.len();
    }
    let mut replays = Vec::new();
    for (index, signature) in signatures.iter().copied().enumerate() {
        let owner_lower_bound = index
            .checked_sub(1)
            .and_then(|previous| signatures.get(previous).copied())
            .unwrap_or(0);
        let limit = signatures.get(index + 1).copied().unwrap_or(payload.len());
        let Some((curve_id, replay_offset)) = id_ending_at(payload, signature) else {
            continue;
        };
        let reference_start = signature + SIGNATURE.len();
        let Ok((control_point_start, after_control_point_start)) =
            psb::reference_id(payload, reference_start)
        else {
            continue;
        };
        if payload.get(after_control_point_start..after_control_point_start + 3)
            != Some(&[0xfb, 0xe2, 0xf7])
        {
            continue;
        }
        let Ok((successor_reference, control_body_start)) =
            psb::reference_id(payload, after_control_point_start + 3)
        else {
            continue;
        };
        let Some(separator_limit) = limit.checked_sub(3) else {
            continue;
        };
        let mut first_separators = (control_body_start..separator_limit).filter_map(|offset| {
            (payload.get(offset..offset + 3) == Some(&[0x18, 0xf1, 0xf7]))
                .then(|| {
                    let (reference, after) = psb::reference_id(payload, offset + 3).ok()?;
                    (reference == control_point_start && payload.get(after) == Some(&0xe2))
                        .then_some((offset, after + 1))
                })
                .flatten()
        });
        let Some((first_separator, first_body_start)) = first_separators.next() else {
            continue;
        };
        if first_separators.next().is_some() {
            continue;
        }
        let Some(terminal_limit) = limit.checked_sub(4) else {
            continue;
        };
        let mut terminals = (first_body_start..terminal_limit).filter_map(|offset| {
            (payload.get(offset..offset + 3) == Some(&[0x18, 0xf2, 0xf7]))
                .then(|| {
                    let (reference, after) = psb::reference_id(payload, offset + 3).ok()?;
                    (payload.get(after..after + 2) == Some(&[0xf6, 0xe3])).then_some((
                        offset,
                        after + 2,
                        reference,
                    ))
                })
                .flatten()
        });
        let Some((terminal, terminal_end, terminal_reference)) = terminals.next() else {
            continue;
        };
        if terminals.next().is_some() {
            continue;
        }
        let mut middle_separators = (first_body_start..terminal)
            .filter(|offset| payload.get(*offset..*offset + 2) == Some(&[0x18, 0xe2]));
        let (Some(second_separator), Some(third_separator), None) = (
            middle_separators.next(),
            middle_separators.next(),
            middle_separators.next(),
        ) else {
            continue;
        };
        let bodies = [
            &payload[control_body_start..first_separator],
            &payload[first_body_start..second_separator],
            &payload[second_separator + 2..third_separator],
            &payload[third_separator + 2..terminal],
        ];
        if bodies.iter().any(|body| body.is_empty()) {
            continue;
        }
        let Some(owner) = surface_rows
            .iter()
            .rev()
            .find(|row| row.offset > owner_lower_bound && row.offset < replay_offset)
        else {
            continue;
        };
        if owner.kind != SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder) {
            continue;
        }
        let owner_frame =
            decode_tabulated_cylinder_frame(&payload[owner.offset..replay_offset], &cache)
                .map(|(frame, _)| frame);
        let decode_point = |body: &[u8]| {
            let (first, after_first) =
                scalar::decode_tabulated_cylinder_first_coordinate(body, 0, &cache)?;
            let (second, end) = owner_frame
                .as_ref()
                .and_then(|frame| paired_short_second_coordinate(body, after_first, frame))
                .or_else(|| {
                    scalar::decode_tabulated_cylinder_second_coordinate(body, after_first, &cache)
                })?;
            (end == body.len() && first.is_finite() && second.is_finite())
                .then_some([first, second])
        };
        let control_points = std::array::from_fn(|index| decode_point(bodies[index]));
        let Some(last_control_point) = control_point_start.checked_add(3) else {
            continue;
        };
        let control_point_bodies = [
            bodies[0].to_vec(),
            bodies[1].to_vec(),
            bodies[2].to_vec(),
            bodies[3].to_vec(),
        ];
        let body = payload[replay_offset..terminal_end].to_vec();
        let parameter_body = [0x18, 0xe6, 0x0f, 0xe6].to_vec();
        replays.push(TabulatedCylinderCurveReplay {
            body,
            surface_id: owner.id,
            curve_id,
            curve_type: 0x13,
            flip: 0x01,
            tangent_condition: 0x00,
            degree: 3,
            parameter_body,
            control_point_ids: [
                control_point_start,
                control_point_start + 1,
                control_point_start + 2,
                last_control_point,
            ],
            successor_reference,
            control_point_bodies: control_point_bodies.map(Into::into),
            control_points,
            terminal_reference,
            offset: replay_offset,
            surface_row_offset: owner.offset,
        });
    }
    replays.as_mut_slice().sort_by_key(|left| left.offset);
    replays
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

/// The envelope close of a surface body found by its scalar grammar alone,
/// without the plane local-system recovery of [`surface_body_compound_close`].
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
        if let Some((_, mut cursor)) = decode_tabulated_cylinder_frame(body, cache) {
            if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
                if let Ok((_, next)) = psb::reference_id(body, cursor + 1) {
                    cursor = next;
                }
            }
            if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
                return Some(cursor);
            }
        }
    }
    if kind == SurfaceKind::TorusOrSphere {
        if let Some(close) = (0..body.len()).find(|&close| {
            body[close] == psb::token::COMPOUND_CLOSE
                && decode_positional_torus_frame(&body[..close], cache).is_some()
        }) {
            return Some(close);
        }
    }
    let mut cursor = 0;
    while cursor < body.len() {
        if body[cursor] == psb::token::COMPOUND_CLOSE {
            return Some(cursor);
        }
        if body[cursor] == psb::token::ENTITY_REF {
            if let Ok((_, next)) = psb::reference_id(body, cursor + 1) {
                cursor = next;
                continue;
            }
        }
        if let Some((_, next)) = decode_row_scalar(kind, body, cursor, cache) {
            cursor = next;
        } else {
            cursor += 1;
        }
    }
    None
}

fn first_compound_close(payload: &[u8], start: usize, end: usize) -> Option<usize> {
    const OUTLINE_PAIR_SEPARATOR_CLOSE: &[u8] = &[0x00, 0x0c, 0x98, psb::token::COMPOUND_CLOSE];

    let separator_close =
        cadmpeg_core::bytes::find_in(payload, OUTLINE_PAIR_SEPARATOR_CLOSE, start, end)
            .map(|offset| offset + OUTLINE_PAIR_SEPARATOR_CLOSE.len() - 1);
    for token in psb::tokens(payload.get(start..end)?) {
        match token.kind {
            psb::TokenKind::CompoundClose => {
                return Some(
                    separator_close.map_or(start + token.offset, |separator_close| {
                        separator_close.min(start + token.offset)
                    }),
                );
            }
            psb::TokenKind::NamedRecord => return separator_close,
            _ => {}
        }
    }
    separator_close
}

fn plane_local_system_compound_close(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<usize>, CodecError> {
    let structural_close = if let Some((_, consumed)) = payload
        .get(start..end)
        .and_then(|body| scalar::sheet_frames::plane_prefix(body, cache))
    {
        first_compound_close(payload, start + consumed, end)
    } else {
        first_compound_close(payload, start, end)
    };
    for close in start..end {
        if payload.get(close) == Some(&psb::token::COMPOUND_CLOSE)
            && matches!(
                plane_local_system_reading(ctx, &payload[start..close], cache, losses)?,
                PlaneLocalSystemReading::Frame(..)
            )
        {
            return Ok(Some(close));
        }
    }
    Ok(structural_close)
}

/// The declared slots of a bounded spline scalar body, with their source
/// tokens, or `None` when the body does not encode exactly its declared slots.
///
/// This is the same bounded scalar body [`scalar_slots`] reads, with the spline
/// coordinate lanes added, and it obeys the same two rules: a body that ends
/// before its declared count is refused, and a body with bytes left after its
/// last declared slot is refused. An unresolved seven-byte token is a slot the
/// body does encode; it stays in position with no value. A `f9 00`
/// continuation in an interpolation-point field encodes the final zero slot of
/// its tuple with no token bytes of its own.
fn named_spline_scalar_slots(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<ScalarTokenSlot>> {
    let mut slots = Vec::new();
    let mut cursor = psb::Cursor::new(body);
    let mut continued_tuple = false;
    while slots.len() < count {
        if matches!(name, "i_pnts" | "i_points")
            && cursor.take_slice_if(&[psb::token::SCALAR_BODY, 0x00])
        {
            continued_tuple = true;
            continue;
        }
        let start = cursor.pos();
        let Some(value) =
            cursor.take_with(|data, pos| named_spline_scalar_slot(family, name, data, pos, cache))
        else {
            break;
        };
        slots.push((value, body[start..cursor.pos()].to_vec()));
    }
    if matches!(name, "i_pnts" | "i_points")
        && continued_tuple
        && cursor.pos() == body.len()
        && slots.len() + 1 == count
    {
        slots.push((Some(0.0), Vec::new()));
    }
    if slots.len() != count {
        refusal.state(scalar_body_refusal(body, count, slots.len(), cursor.pos()));
        return None;
    }
    if cursor.pos() != body.len() {
        refusal.state(trailing_scalar_body_refusal(body, count, cursor.pos()));
        return None;
    }
    Some(slots)
}

fn named_vector_scalar_body_len(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<usize> {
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
    (body.first() == Some(&psb::token::SCALAR_BODY)).then_some(())?;
    let (dimensions, dimensions_end) = compact_int(body, 1);
    let (count, values_start) = compact_int(body, dimensions_end);
    (dimensions_end > 1 && values_start > dimensions_end).then_some(())?;
    let slot_count = usize::try_from(dimensions)
        .ok()?
        .checked_mul(usize::try_from(count).ok()?)?;
    let mut cursor = psb::Cursor::at(body, values_start);
    let mut slots = 0;
    while slots < slot_count {
        if matches!(name, "i_pnts" | "i_points")
            && cursor.take_slice_if(&[psb::token::SCALAR_BODY, 0x00])
        {
            continue;
        }
        cursor.take_with(|data, pos| named_spline_scalar_slot(family, name, data, pos, cache))?;
        slots += 1;
    }
    Some(cursor.pos())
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

/// The value bytes of a counted `params` body whose declared slot count those
/// bytes can carry, or `None` when the record states no such body.
///
/// `body.get(values_start..)` refuses a `values_start` past the body: such a
/// record states no value bytes at all, and it is refused rather than read as
/// "zero bytes remain". The count bound is the one
/// [`counted_parameter_scalar_slots`] enforces: at most
/// [`MAX_COUNTED_PARAMETER_SLOTS_PER_BYTE`] slots come from one byte, and that
/// walk answers only a parse ending on the last byte with exactly `count`
/// slots, so a denser count states more slots than the bytes carry. The bound
/// runs before the counted token walk and final scalar construction, so an
/// impossible count cannot allocate slot storage.
fn admitted_counted_parameter_body(body: &[u8], values_start: usize, count: u32) -> Option<&[u8]> {
    let remaining = body.get(values_start..)?;
    let value_bytes = u64::from(count).div_ceil(MAX_COUNTED_PARAMETER_SLOTS_PER_BYTE);
    bounded_len(value_bytes, 1, remaining.len()).map(|_| remaining)
}

fn counted_parameter_scalar_slots(
    body: &[u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<Vec<ScalarTokenSlot>> {
    let state_count = body.len() + 1;
    let mut states = Vec::new();
    states.resize_with(state_count, BTreeMap::new);
    states[0].insert(0, CountedParameterParse::Unique(Vec::new()));
    for cursor in 0..body.len() {
        let current = std::mem::take(&mut states[cursor]);
        for (slots_used, parse) in current {
            if slots_used >= count {
                continue;
            }
            let run = match body[cursor] {
                0xe5 => 2,
                0xe6 => 3,
                _ => 0,
            };
            if run > 0 {
                if slots_used
                    .checked_add(run)
                    .is_some_and(|next| next <= count)
                {
                    let mut slots = counted_parameter_suffix(Some(0.0), &body[cursor..=cursor]);
                    slots.extend(std::iter::repeat_n((Some(0.0), Vec::new()), run - 1));
                    add_counted_parameter_state(
                        &mut states[cursor + 1],
                        slots_used + run,
                        advance_counted_parameter_parse(parse, slots),
                    );
                }
                continue;
            }

            if body[cursor] == 0x18 {
                add_counted_parameter_state(
                    &mut states[cursor + 1],
                    slots_used + 1,
                    advance_counted_parameter_parse(
                        clone_counted_parameter_parse(&parse),
                        counted_parameter_suffix(Some(0.0), &[0x18]),
                    ),
                );
                if let Some((value, next)) = scalar::decode_in_lane(body, cursor, cache)
                    .filter(|(_, next)| *next > cursor + 1)
                {
                    add_counted_parameter_state(
                        &mut states[next],
                        slots_used + 1,
                        advance_counted_parameter_parse(
                            parse,
                            counted_parameter_suffix(Some(value), &body[cursor..next]),
                        ),
                    );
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
                add_counted_parameter_state(
                    &mut states[next],
                    slots_used + 1,
                    advance_counted_parameter_parse(
                        parse,
                        counted_parameter_suffix(value, &body[cursor..next]),
                    ),
                );
            }
        }
    }
    match states[body.len()].remove(&count) {
        Some(CountedParameterParse::Unique(slots)) => Some(slots),
        Some(CountedParameterParse::Ambiguous) | None => None,
    }
}

enum CountedParameterParse {
    Unique(Vec<ScalarTokenSlot>),
    Ambiguous,
}

fn advance_counted_parameter_parse(
    parse: CountedParameterParse,
    mut suffix: Vec<ScalarTokenSlot>,
) -> CountedParameterParse {
    match parse {
        CountedParameterParse::Unique(mut slots) => {
            slots.append(&mut suffix);
            CountedParameterParse::Unique(slots)
        }
        CountedParameterParse::Ambiguous => CountedParameterParse::Ambiguous,
    }
}

fn clone_counted_parameter_parse(parse: &CountedParameterParse) -> CountedParameterParse {
    let CountedParameterParse::Unique(slots) = parse else {
        return CountedParameterParse::Ambiguous;
    };
    let mut copy = Vec::new();
    for (value, token) in slots {
        copy.push((*value, token.clone()));
    }
    CountedParameterParse::Unique(copy)
}

fn counted_parameter_suffix(value: Option<f64>, token: &[u8]) -> Vec<ScalarTokenSlot> {
    let token = token.to_vec();
    let slots = vec![(value, token)];
    slots
}

fn add_counted_parameter_state(
    states: &mut BTreeMap<usize, CountedParameterParse>,
    slots_used: usize,
    candidate: CountedParameterParse,
) {
    match states.entry(slots_used) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(candidate);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            entry.insert(CountedParameterParse::Ambiguous);
        }
    }
}

fn named_spline_scalar_slot(
    family: &SurfacePrototypeFamily,
    name: &str,
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(Option<f64>, usize)> {
    let head = *body.get(offset)?;
    if head == 0x18 && offset + 1 == body.len() {
        return Some((Some(0.0), offset + 1));
    }
    if matches!(head, 0x0d | 0x0f | 0x18 | 0xe4 | 0xe6) {
        return scalar::decode_in_lane(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(head, 0x29 | 0x2a | 0x2e | 0x2f | 0x42 | 0x43 | 0x47 | 0x48) {
        return scalar::decode_in_lane(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(head, 0x28 | 0x41) {
        return scalar::ieee8(body, offset, 0x3f).map(|(value, next)| (Some(value), next));
    }
    if name == "params" && head == 0x2d {
        return scalar::ieee8(body, offset, 0x40).map(|(value, next)| (Some(value), next));
    }
    if matches!(head, 0x2d | 0x46) {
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
    if head == 0x71 {
        return scalar::decode_in_lane(body, offset, cache)
            .map(|(value, next)| (Some(value), next));
    }
    if matches!(name, "i_pnts" | "i_points") && matches!(head, 0xb3 | 0xb9) {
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

/// Why a bounded scalar body was refused, stated for the record that holds it.
///
/// The decoder that refuses knows the slot and the byte; the reader that
/// reports knows the record and the field. This carries the first to the
/// second, so a refusal names its instance instead of leaving only an opaque
/// body behind.
#[derive(Debug, Default)]
struct ScalarBodyRefusal(Option<String>);

impl ScalarBodyRefusal {
    fn state(&mut self, reason: String) {
        self.0 = Some(reason);
    }

    /// The stated reason, when the body was refused for one.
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

/// The declared slots of a prototype `envlp` body, read in the member-frame
/// slot lane with the envelope's angular literals.
///
/// The same refusals as [`scalar_slots`] apply: a byte no form defines, a body
/// that ends before its declared count, and bytes after the last slot.
fn envelope_scalar_slots(
    body: &[u8],
    count: usize,
    refusal: &mut ScalarBodyRefusal,
) -> Option<Vec<Option<f64>>> {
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
            let end = slots.len() + usize::from(head - 0xe3);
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
    if !view.is_empty() {
        refusal.state(trailing_scalar_body_refusal(body, count, view.position()));
        return None;
    }
    Some(slots)
}

/// Decode one envelope scalar whose first byte `head` was already read.
fn envelope_scalar(head: u8, view: &mut cadmpeg_core::decode::View<'_>) -> Option<f64> {
    if let Some(angle) = scalar::sweep::angle(head) {
        return Some(angle);
    }
    let replaced_angle = (head <= 0x02)
        .then(|| {
            view.unread()
                .first()
                .copied()
                .and_then(scalar::sweep::angle)
        })
        .flatten();
    let Some(angle) = replaced_angle else {
        return crate::assembly::frame_scalar(head, view);
    };
    view.skip(1)?;
    let mut raw = angle.to_be_bytes();
    let low = usize::from(head) + 1;
    raw.get_mut(8 - low..)?.copy_from_slice(view.take(low)?);
    // endian-exception: reconstructed-scalar
    let value = f64::from_be_bytes(raw);
    value.is_finite().then_some(value)
}

/// The reason a bounded scalar body states no slot at `cursor`: the byte no
/// scalar form defines, or the end of a body that declares more slots than it
/// encodes.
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

/// The reason a bounded scalar body that encodes every declared slot is still
/// refused: bytes are left after the last slot.
fn trailing_scalar_body_refusal(body: &[u8], count: usize, cursor: usize) -> String {
    format!(
        "declares {count} scalar slots and ends them at byte {cursor} of {}",
        body.len()
    )
}

type ScalarTokenSlot = (Option<f64>, Vec<u8>);

/// The `count` surface-row scalar slots `body` states, each with the bytes it
/// was decoded from, and the offset the decode ended at.
///
/// `None` when the body states no such table. The format skips no byte between
/// slot encodings, so a byte this lane defines no scalar form for ends the
/// table, and a body that runs out before `count` slots states fewer slots than
/// it declares. Neither is padded. Every slot of a returned table therefore
/// holds a value and the non-empty byte run it was decoded from, and those byte
/// runs are exactly the bytes from zero to the returned offset.
///
/// The offset is returned because a caller that owns the field's end decides
/// whether the table is allowed to stop short of it; that is the caller's
/// question, not this one's.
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

/// Read one surface row scalar token and the offset that follows it.
fn surface_row_token(
    body: &[u8],
    cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    if body[cursor] == 0x18 && cursor + 1 == body.len() {
        Some((0.0, cursor + 1))
    } else {
        scalar::decode_in_surface_row_lane(body, cursor, cache)
    }
}

/// Fill `count` slots with one scalar token each.
fn token_slots(
    body: &[u8],
    count: usize,
    read: impl Fn(usize) -> Option<(f64, usize)>,
) -> Option<ScalarTokenTable<'_>> {
    let mut slots = Vec::new();
    let mut cursor = 0;
    while cursor < body.len() && slots.len() < count {
        let (value, next) = read(cursor)?;
        // Every reader reports the bytes it reads, so
        // `cursor < next <= body.len()`. The `get` is the bounded access, not
        // a second test of that range.
        let token = body.get(cursor..next)?;
        slots.push((Some(value), token));
        cursor = next;
    }
    (slots.len() == count).then_some(ScalarTokenTable {
        slots,
        consumed: cursor,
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

/// Fill `count` slots from runs that each repeat one finite value.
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
    token_slots(body, count, |cursor| match body[cursor] {
        0x04 => Some((f64::from_bits(0x3fef_ffff_ffff_ffff), cursor + 1)),
        0x0e => Some((0.5, cursor + 1)),
        _ => {
            let (value, next) = surface_row_token(body, cursor, cache)?;
            let token = body.get(cursor..next)?;
            Some((signed_world_coordinate(token).unwrap_or(value), next))
        }
    })
}

fn plane_envelope_angular_scalar_slots_with_tokens_and_end<'a>(
    body: &'a [u8],
    count: usize,
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    plane_envelope_run_slots(body, count, |cursor, previous| {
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
    // The helper states every other condition. This is the caller's own: the
    // envelope owns the whole body, so a table that stops short of its end
    // leaves bytes no slot accounts for.
    (slots.consumed == body.len()).then_some(slots)
}

fn complete_standard_plane_envelope_slots<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    (body.first() != Some(&0x0e)).then_some(())?;
    let scalars = body.strip_suffix(&[0xf7, 0x0c]).unwrap_or(body);
    let stateful = complete_plane_envelope_slots(scalars, 10, cache);
    let literal = || {
        let slots = plane_envelope_scalar_slots_with_tokens_and_end(scalars, 10, cache)?;
        (slots.consumed == scalars.len()
            && slots
                .slots
                .iter()
                .all(|slot| slot.0.is_some_and(f64::is_finite)))
        .then_some(slots)
    };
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
        let (slots, pairs) = if bounded.first() == Some(&0x0e) {
            let slots = complete_plane_envelope_slots(&bounded[1..], 9, cache).or_else(|| {
                complete_plane_envelope_slots_with_final_positive_dict(&bounded[1..], 8, cache)
            });
            let Some(slots) = slots else {
                continue;
            };
            (slots, [[3, 6], [4, 7], [5, 8]])
        } else {
            let Some(slots) = complete_standard_plane_envelope_slots(bounded, cache) else {
                continue;
            };
            (slots, [[4, 7], [5, 8], [6, 9]])
        };
        let axis_aligned = plane_envelope_has_one_held_coordinate(&slots.slots, pairs);
        if axis_aligned
            || plane_envelope_boundary_has_local_system(ctx, body, offset, cache, losses)?
        {
            return Ok(Some(offset));
        }
    }
    Ok(None)
}

fn plane_envelope_has_one_held_coordinate(
    slots: &[(Option<f64>, &[u8])],
    pairs: [[usize; 2]; 3],
) -> bool {
    pairs
        .into_iter()
        .filter(|[first, second]| slots[*first].1 == slots[*second].1)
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
    let Some(local_system_close) = plane_local_system_compound_close(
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
    let frame_body = &body[local_system_start..local_system_close];
    if matches!(
        plane_local_system_reading(ctx, frame_body, cache, losses)?,
        PlaneLocalSystemReading::Frame(..)
    ) {
        return Ok(true);
    }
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

/// The declared slots of a bounded `local_sys` scalar body, in stored order,
/// or `None` when the body does not encode exactly its declared slots.
///
/// This body is the same bounded scalar body [`scalar_slots`] reads, with the
/// `local_sys` slot forms added, and it obeys the same two rules: a body that
/// ends before its declared count is refused, and a body with bytes left after
/// its last declared slot is refused. An `e7 <count>` run advances over
/// inherited slots that the body does encode and that carry no value; those
/// slots are `None` and are not omitted slots.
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
            let (inherited_count, next) = compact_int(body, cursor + 1);
            let Ok(inherited_count) = usize::try_from(inherited_count) else {
                return None;
            };
            if next <= cursor + 1
                || inherited_count == 0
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
        if body[cursor] == 0x18 && cursor + 1 == body.len() {
            slots.push(Some(0.0));
            cursor += 1;
            continue;
        }
        if body.get(cursor..cursor + 2) == Some(&[0x18, 0xe5]) {
            if slots.len() + 3 > count {
                return None;
            }
            slots.extend([Some(0.0), Some(1.0), Some(0.0)]);
            cursor += 2;
            continue;
        }
        if body.get(cursor) == Some(&0x18)
            && (body
                .get(cursor + 1)
                .is_some_and(|byte| matches!(byte, 0x10 | 0xe4 | 0xe6 | 0xe7))
                || (body
                    .get(cursor + 1)
                    .is_some_and(|byte| scalar::is_named_local_system_coordinate_opener(*byte))
                    && scalar::decode_named_local_system_coordinate(
                        body,
                        cursor + 1,
                        slots.len() + 1,
                        cache,
                    )
                    .is_some()))
        {
            slots.push(Some(0.0));
            cursor += 1;
            continue;
        }
        if body.get(cursor) == Some(&0x10) {
            slots.push(Some(0.0));
            cursor += 1;
            continue;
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
    let magnitudes = supports.map(|support| {
        support
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt()
    });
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
            let first_magnitude = magnitudes[*first];
            let second_magnitude = magnitudes[*second];
            let scale = first_magnitude.max(second_magnitude);
            let support_dot = supports[*first]
                .iter()
                .zip(supports[*second])
                .map(|(first, second)| first * second)
                .sum::<f64>();
            first_magnitude > EPS_PLANE_FRAME_NONZERO
                && second_magnitude > EPS_PLANE_FRAME_NONZERO
                && (first_magnitude - second_magnitude).abs()
                    <= EPS_PLANE_FRAME_SCALE * scale.max(1.0)
                && support_dot.abs()
                    <= EPS_PLANE_FRAME_ORTHOGONAL * first_magnitude * second_magnitude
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
    let cross = [
        first[1].mul_add(second[2], -(first[2] * second[1])),
        first[2].mul_add(second[0], -(first[0] * second[2])),
        first[0].mul_add(second[1], -(first[1] * second[0])),
    ];
    if cross.iter().any(|component| !component.is_finite()) {
        return PlaneFrame {
            cross_overflow: true,
            ..PlaneFrame::without_directions(origin)
        };
    }
    let magnitude = cross.iter().map(|value| value * value).sum::<f64>().sqrt();
    let normal = (magnitude > EPS_PLANE_FRAME_NONZERO)
        .then(|| plane_unit_direction(cross, magnitude))
        .flatten();
    PlaneFrame::with_directions(origin, u_axis, normal)
}

fn plane_direct_frame(slots: &[Option<f64>]) -> PlaneFrame {
    plane_triple_frame(slots, [[0, 1, 2], [3, 4, 5], [6, 7, 8]])
}

fn plane_matrix_frame(slots: &[Option<f64>]) -> PlaneFrame {
    plane_triple_frame(slots, [[0, 3, 6], [1, 4, 7], [2, 5, 8]])
}

/// The frame whose stored `[u axis, zero rank, normal]` slots are at the given
/// indices, with the origin in slots 9 to 11.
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
    let u_magnitude = u_axis.iter().map(|value| value * value).sum::<f64>().sqrt();
    let normal_magnitude = normal.iter().map(|value| value * value).sum::<f64>().sqrt();
    let scale = u_magnitude.max(normal_magnitude).max(1.0);
    let orthogonal = u_axis
        .into_iter()
        .zip(normal)
        .map(|(u, normal)| u * normal)
        .sum::<f64>();
    if zero_rank.into_iter().any(|value| value != 0.0)
        || !u_magnitude.is_finite()
        || !normal_magnitude.is_finite()
        || u_magnitude <= EPS_PLANE_FRAME_NONZERO
        || normal_magnitude <= EPS_PLANE_FRAME_NONZERO
        || (u_magnitude - normal_magnitude).abs() > EPS_PLANE_FRAME_SCALE * scale
        || orthogonal.abs() > EPS_PLANE_FRAME_ORTHOGONAL * u_magnitude * normal_magnitude
    {
        return PlaneFrame::without_directions(origin);
    }
    PlaneFrame::with_directions(
        origin,
        plane_unit_direction(u_axis, u_magnitude),
        plane_unit_direction(normal, normal_magnitude),
    )
}

#[cfg(test)]
fn complete_plane_local_system_slots(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<[f64; 12]> {
    crate::decode::with_service_context(|ctx| {
        complete_plane_local_system(ctx, body, cache, &mut Vec::new())
    })
    .expect("plane local system fits service limits")
    .map(|(slots, _)| slots.get())
}

/// What one bounded plane local-system body states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PlaneLocalSystemReading {
    /// A complete admitted twelve-slot frame.
    Frame(
        cadmpeg_ir::units::FiniteVector<12>,
        scalar::PlaneSupportFrameLayout,
    ),
    /// A compact rotation whose complete-field admission fails for the reason.
    Refused(&'static str),
    /// No production reads the body.
    Unread,
}

impl PlaneLocalSystemReading {
    fn frame(
        self,
    ) -> Option<(
        cadmpeg_ir::units::FiniteVector<12>,
        scalar::PlaneSupportFrameLayout,
    )> {
        match self {
            Self::Frame(slots, layout) => Some((slots, layout)),
            Self::Refused(_) | Self::Unread => None,
        }
    }
}

/// Read one bounded body as a complete plane local system and record the
/// refusal of a compact rotation that fails its complete-field admission.
pub(crate) fn complete_plane_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    Option<(
        cadmpeg_ir::units::FiniteVector<12>,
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

/// Read one bounded body as a plane local system. Only work-cap losses go to
/// `losses`, so a search over candidate compound closes can call it at a data
/// `e3`.
pub(crate) fn plane_local_system_reading(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &scalar::ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneLocalSystemReading, CodecError> {
    let mut linkage_view = cadmpeg_core::decode::View::over_retained(body);
    for close in 0..body.len() {
        if linkage_view.seek(close).is_none()
            || linkage_view.u8() != Some(0xe1)
            || linkage_view.u8() != Some(psb::token::ENTITY_REF)
        {
            continue;
        }
        let Ok((reference, end)) = psb::reference_id(body, close + 2) else {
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
    if let Some(rotation) = rotation {
        return Ok(match rotation {
            Ok(values) => PlaneLocalSystemReading::Frame(
                values,
                scalar::PlaneSupportFrameLayout::CompactRotation,
            ),
            Err(reason) => {
                if let Some(prefix) = compact_body.strip_suffix(&[0x00, 0x0c, 0x98]) {
                    let mut normalized = Vec::new();
                    normalized.extend_from_slice(prefix);
                    normalized.push(0x18);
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
    if let Some(prefix) = frame_body.strip_suffix(&[0x00, 0x0c, 0x98]) {
        let mut normalized = Vec::new();
        normalized.extend_from_slice(prefix);
        normalized.push(0x18);
        return plane_local_system_reading(ctx, &normalized, cache, losses);
    }
    Ok(PlaneLocalSystemReading::Unread)
}

/// Decode the e3-bounded local-system chunk following each plane envelope.
#[cfg(test)]
pub(crate) fn plane_local_systems(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    plane_local_systems_for_rows(ctx, payload, &rows(payload), losses)
}

pub(crate) fn plane_local_systems_for_rows(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    let parameters = parameter_records_for_rows(ctx, payload, rows, losses)?;
    plane_local_systems_for_rows_with_parameters(ctx, payload, rows, &parameters, losses)
}

pub(crate) fn plane_local_systems_for_rows_with_parameters(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    rows: &[SurfaceRow],
    parameters: &[SurfaceParameterRecord],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    plane_local_systems_for_rows_with_parameters_cached(
        ctx,
        &scalar::ScalarCache::from_section(payload),
        payload,
        rows,
        parameters,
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

    /// Whether an angular-frame loss already attributes this local system.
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
            let row_end = rows
                .get(index + 1)
                .map_or(payload.len(), |next| next.offset);
            (row, row_end)
        });
    let mut systems = Vec::new();
    for (row, row_end) in headers {
        let Some(envelope_start) = positional_body_start(payload, row) else {
            continue;
        };
        let parameter = unique_surface_parameter(parameters, row.id)
            .filter(|parameter| parameter.offset == row.offset);
        let parameter_close = parameter
            .filter(|parameter| parameter.boundary == SurfaceBodyBoundary::CompoundClose)
            .map(|parameter| parameter.body_offset + parameter.body.len());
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
            let chunk_start = envelope_close + 1;
            let chunk_end = plane_local_system_compound_close(
                ctx,
                payload,
                chunk_start,
                row_end,
                cache,
                losses,
            )?;
            let Some(chunk_end) = chunk_end else {
                continue;
            };
            if chunk_end <= chunk_start {
                continue;
            }
            let body = &payload[chunk_start..chunk_end];
            let reading = plane_local_system_reading(ctx, body, cache, losses)?;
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

type PlaneFrameReading = Option<(
    cadmpeg_ir::units::FiniteVector<12>,
    scalar::PlaneSupportFrameLayout,
)>;

/// Origin, first parameter direction, and plane normal of a decoded reading.
fn plane_reading_chart(
    slots: cadmpeg_ir::units::FiniteVector<12>,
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

/// Whether the reading's chart maps the envelope rectangle onto the stored
/// extrema; the second parameter direction is `normal x first`.
fn plane_reading_reproduces_envelope(
    chart: ([f64; 3], [f64; 3], [f64; 3]),
    envelope: &[f64; 10],
) -> bool {
    let (origin, first, normal) = chart;
    let second = [
        normal[1] * first[2] - normal[2] * first[1],
        normal[2] * first[0] - normal[0] * first[2],
        normal[0] * first[1] - normal[1] * first[0],
    ];
    scalar::sheet_frames::chart_reproduces_envelope(envelope, origin, first, second)
}

/// Choose between a support-frame production and an angular-stream rotation
/// that both admit the same local-system bytes.
///
/// The plane's own envelope stores the parameter rectangle and the XYZ extrema
/// of its image. A reading whose chart reproduces those extrema owns the
/// bytes. When the angular rotation reproduces them and the production's frame
/// does not, the rotation replaces it. When both reproduce them with different
/// frames, neither is chosen and the refusal is attributed.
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
    // The same scaled tolerance as the envelope corner comparison, so charts
    // far from the model origin are not told apart by rounding alone.
    let close = |left: [f64; 3], right: [f64; 3]| {
        left.into_iter().zip(right).all(|(left, right)| {
            (left - right).abs()
                <= scalar::EPS_SUPPORT_FRAME_AGREEMENT * left.abs().max(right.abs()).max(1.0)
        })
    };
    let angular_chart = plane_reading_chart(angular, rotation);
    if !plane_reading_reproduces_envelope(production, &envelope) {
        return Some((angular, rotation));
    }
    let same = angular_chart.is_some_and(|chart| {
        close(chart.0, production.0) && close(chart.1, production.1) && close(chart.2, production.2)
    });
    if same {
        return Some((slots, layout));
    }
    losses.push(crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.note(format!(
        "Plane {plane} local system at payload byte {offset}: an angular rotation and a support-frame production both reproduce the envelope extrema with different charts; neither is chosen and its bytes remain native",
    )));
    None
}

/// Decode plane positional envelope bodies into their two defined layouts.
/// Framing a plane body can stop a local-system search at a work cap; its
/// loss goes to `losses`.
#[cfg(test)]
pub(crate) fn plane_envelopes_with_losses(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    plane_envelopes_for_rows(ctx, payload, &rows(payload), losses, |_| true)
}

#[cfg(test)]
pub(crate) fn plane_envelopes(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    plane_envelopes_with_losses(ctx, payload, &mut Vec::new())
}

/// Decode plane envelopes from a DEPDB cross-section namespace.
#[cfg(test)]
pub(crate) fn cross_section_plane_envelopes(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    plane_envelopes_for_rows(ctx, payload, &cross_section_rows(payload), losses, |_| true)
}

fn copied_plane_envelope_tokens(slots: &ScalarTokenTable<'_>) -> Vec<Vec<u8>> {
    let mut tokens = Vec::new();
    for (_, raw) in &slots.slots {
        tokens.push(raw.to_vec());
    }
    tokens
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
    )
}

pub(crate) fn plane_envelopes_for_rows_cached(
    ctx: &DecodeContext<'_>,
    cache: &scalar::ScalarCache,
    payload: &[u8],
    all_rows: &[SurfaceRow],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    include: impl Fn(&SurfaceRow) -> bool,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    const NAMED_OUTLINE: &[u8] = b"outline\0\xf9\x02\x03";
    let headers = all_rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind == SurfaceKind::Plane && include(row))
        .filter_map(|(index, row)| {
            positional_body_start(payload, row).map(|body_start| {
                let row_end = all_rows
                    .get(index + 1)
                    .map_or(payload.len(), |next| next.offset);
                (row, body_start, row_end)
            })
        });
    let mut envelopes = Vec::new();
    for (row, body_start, row_end) in headers {
        let Some(body) = payload.get(body_start..row_end) else {
            continue;
        };
        let Some(body_end) =
            surface_body_compound_close(ctx, SurfaceKind::Plane, body, cache, losses)?
                .map(|relative| body_start + relative)
        else {
            continue;
        };
        let body = &payload[body_start..body_end];
        let (envelope, corner_coordinate_equal, slots) = if body.first() == Some(&0x0e) {
            let slots = match complete_plane_envelope_slots(&body[1..], 9, cache) {
                Some(slots) => Some(slots),
                None => {
                    complete_plane_envelope_slots_with_final_positive_dict(&body[1..], 8, cache)
                }
            };
            let Some(slots) = slots else {
                losses.push(crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note(format!(
                    "Plane {} envelope at byte {} has no complete admitted scalar frame; its bytes remain native",
                    row.id, body_start
                )));
                continue;
            };
            (
                PlaneEnvelope::Compact {
                    prefix: [slots.slots[0].0, slots.slots[1].0, slots.slots[2].0],
                    corners_3d: [
                        [slots.slots[3].0, slots.slots[4].0, slots.slots[5].0],
                        [slots.slots[6].0, slots.slots[7].0, slots.slots[8].0],
                    ],
                },
                [
                    slot_equality(&slots.slots[3], &slots.slots[6]),
                    slot_equality(&slots.slots[4], &slots.slots[7]),
                    slot_equality(&slots.slots[5], &slots.slots[8]),
                ],
                slots,
            )
        } else if let Some(slots) = complete_plane_compact_scalar_suffix(body, cache) {
            (
                PlaneEnvelope::Compact {
                    prefix: [slots.slots[0].0, slots.slots[1].0, slots.slots[2].0],
                    corners_3d: [
                        [slots.slots[3].0, slots.slots[4].0, slots.slots[5].0],
                        [slots.slots[6].0, slots.slots[7].0, slots.slots[8].0],
                    ],
                },
                [
                    slot_equality(&slots.slots[3], &slots.slots[6]),
                    slot_equality(&slots.slots[4], &slots.slots[7]),
                    slot_equality(&slots.slots[5], &slots.slots[8]),
                ],
                slots,
            )
        } else {
            let slots = complete_standard_plane_envelope_slots(body, cache);
            let Some(slots) = slots else {
                losses.push(crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.note(format!(
                    "Plane {} envelope at byte {} has no complete admitted scalar frame; its bytes remain native",
                    row.id, body_start
                )));
                continue;
            };
            (
                PlaneEnvelope::Standard {
                    bounds_2d: [
                        [slots.slots[0].0, slots.slots[1].0],
                        [slots.slots[2].0, slots.slots[3].0],
                    ],
                    corners_3d: [
                        [slots.slots[4].0, slots.slots[5].0, slots.slots[6].0],
                        [slots.slots[7].0, slots.slots[8].0, slots.slots[9].0],
                    ],
                },
                [
                    slot_equality(&slots.slots[4], &slots.slots[7]),
                    slot_equality(&slots.slots[5], &slots.slots[8]),
                    slot_equality(&slots.slots[6], &slots.slots[9]),
                ],
                slots,
            )
        };
        let scalar_tokens = copied_plane_envelope_tokens(&slots);
        let body = body.to_vec();
        envelopes.push(PlaneEnvelopeRecord {
            surface_id: row.id,
            body,
            envelope,
            corner_coordinate_equal,
            scalar_tokens: scalar_tokens.into_iter().map(Into::into).collect(),
            row_offset: row.offset,
            offset: body_start,
        });
    }
    for (index, row) in all_rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind == SurfaceKind::Plane && include(row))
    {
        let row_end = all_rows
            .get(index + 1)
            .map_or(payload.len(), |next| next.offset);
        let named_end =
            cadmpeg_core::bytes::find_in(payload, b"srf_prim_ptr(", row.offset, row_end).map_or(
                row_end,
                |prototype| {
                    prototype
                        .checked_sub(2)
                        .filter(|start| {
                            payload.get(*start..prototype)
                                == Some(&[psb::token::NAMED_RECORD, 0x00])
                        })
                        .unwrap_or(prototype)
                },
            );
        let Some(outline) =
            cadmpeg_core::bytes::find_in(payload, NAMED_OUTLINE, row.offset, named_end)
        else {
            continue;
        };
        let scalar_start = outline + NAMED_OUTLINE.len();
        let field_end =
            named_record_boundary(SurfaceKind::Plane, &payload[scalar_start..named_end], cache)
                .map_or(named_end, |relative| scalar_start + relative);
        let Some(slots) =
            scalar_slots_with_tokens_and_end(&payload[scalar_start..field_end], 6, cache)
        else {
            continue;
        };
        // The helper states every other condition. This is this caller's own:
        // the outline field owns the bytes up to `field_end`.
        let consumed = slots.consumed;
        if consumed != field_end - scalar_start {
            continue;
        }
        let scalar_tokens = copied_plane_envelope_tokens(&slots);
        let body = payload[scalar_start..scalar_start + consumed].to_vec();
        envelopes.push(PlaneEnvelopeRecord {
            surface_id: row.id,
            body,
            envelope: PlaneEnvelope::Standard {
                bounds_2d: [[None; 2]; 2],
                corners_3d: [
                    [slots.slots[0].0, slots.slots[1].0, slots.slots[2].0],
                    [slots.slots[3].0, slots.slots[4].0, slots.slots[5].0],
                ],
            },
            corner_coordinate_equal: [
                slot_equality(&slots.slots[0], &slots.slots[3]),
                slot_equality(&slots.slots[1], &slots.slots[4]),
                slot_equality(&slots.slots[2], &slots.slots[5]),
            ],
            scalar_tokens: scalar_tokens.into_iter().map(Into::into).collect(),
            row_offset: row.offset,
            offset: scalar_start,
        });
    }
    envelopes.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(envelopes)
}

fn complete_plane_compact_scalar_suffix<'a>(
    body: &'a [u8],
    cache: &scalar::ScalarCache,
) -> Option<ScalarTokenTable<'a>> {
    if complete_standard_plane_envelope_slots(body, cache).is_some() {
        return None;
    }
    let tokens = scalar_tokens(SurfaceKind::Plane, body, cache);
    let frames = scalar_frames(&tokens);
    let frame = terminal_scalar_frame_of(body, &frames)?;
    if frame.offset == 0 || frame.slots.len() != 9 {
        return None;
    }
    let slots = plane_envelope_scalar_slots_with_tokens_and_end(&body[frame.offset..], 9, cache)?;
    (slots.consumed == body.len() - frame.offset).then_some(())?;
    slots
        .slots
        .iter()
        .all(|(value, _)| value.is_some())
        .then_some(slots)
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

/// Count labeled `srf_prim_ptr` prototypes whose family is known, plus unlabeled
/// `geom_type` prototype records. Production readers use only this count.
pub(crate) fn prototype_count(payload: &[u8]) -> usize {
    let mut named = 0;
    let mut search = 0;
    while let Some(record_start) = find(payload, b"srf_prim_ptr(", search) {
        let family_start = record_start + b"srf_prim_ptr(".len();
        let Some(close) = find(payload, b")\0", family_start) else {
            break;
        };
        if std::str::from_utf8(&payload[family_start..close])
            .ok()
            .and_then(SurfacePrototypeFamily::from_known_name)
            .is_some()
        {
            named += 1;
        }
        search = close + 2;
    }
    let mut unlabeled = 0;
    let mut start = 0;
    while let Some(record) = find(payload, b"srf_prim_ptr\0", start) {
        start = record + b"srf_prim_ptr\0".len();
        let end = find(payload, b"srf_prim_ptr\0", start).unwrap_or(payload.len());
        let Some(kind_label) = find_in(payload, b"geom_type\0", start, end) else {
            continue;
        };
        if payload
            .get(kind_label + b"geom_type\0".len())
            .and_then(|value| SurfaceKind::from_byte(*value))
            .is_some()
        {
            unlabeled += 1;
        }
    }
    named + unlabeled
}

/// Half angle of an apex cone in radians: finite and in `(0, pi/2)`.
///
/// A cone surface record carries an apex, an axis, a reference direction and this half angle,
/// and no radius, so the surface radius is the distance from the apex times the tangent of the
/// half angle. At zero the locus is the axis line and not a surface; the record family states a
/// cylinder through [`SurfaceKind::Cylinder`], whose [`PositionalCylinderFrame`] carries the
/// radius. At `pi/2` the locus is the apex plane, and above it the tangent is negative, which is
/// the same cone about the opposite axis direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ApexConeHalfAngle(PositiveAngle);

impl ApexConeHalfAngle {
    /// Admits a finite half angle in `(0, pi/2)`.
    pub(crate) fn new(value: f64) -> Option<Self> {
        (value < std::f64::consts::FRAC_PI_2).then_some(())?;
        PositiveAngle::new(value).map(Self)
    }
    /// Returns the half angle.
    pub(crate) fn get(self) -> PositiveAngle {
        self.0
    }
}

fn id_ending_at(payload: &[u8], type_offset: usize) -> Option<(u32, usize)> {
    if type_offset >= 2 && matches!(payload[type_offset - 2], 0x80..=0xbf) {
        let (value, end) = compact_int(payload, type_offset - 2);
        if end == type_offset {
            return Some((value, type_offset - 2));
        }
    }
    let start = type_offset.checked_sub(1)?;
    (payload[start] < 0x80).then_some((u32::from(payload[start]), start))
}

#[cfg(test)]
mod tests;
