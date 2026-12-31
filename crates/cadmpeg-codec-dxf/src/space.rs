// SPDX-License-Identifier: Apache-2.0
//! Coordinate systems (OCS/ECS arbitrary-axis rule), drawing units (`$INSUNITS`
//! / `$MEASUREMENT`), bulge-to-arc conversion, and `INSERT` transforms.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

/// Threshold used by the published `AutoCAD` Arbitrary Axis Algorithm (`1 / 64`).
const AAA_THRESHOLD: f64 = 1.0 / 64.0;

/// Minimum vector magnitude accepted as a valid extrusion direction.
const MIN_NORM: f64 = 1.0e-12;

/// Millimetres per angstrom.
const MM_PER_ANGSTROM: f64 = 1.0e-7;
/// Millimetres per nanometre.
const MM_PER_NANOMETER: f64 = 1.0e-6;

/// Drawing length unit resolved from `$INSUNITS`, else `$MEASUREMENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DrawingUnits {
    #[default]
    Unstated,
    Inches,
    Feet,
    Miles,
    Millimeters,
    Centimeters,
    Meters,
    Kilometers,
    Microinches,
    Mils,
    Yards,
    Angstroms,
    Nanometers,
    Microns,
    Decimeters,
    Decameters,
    Hectometers,
    Gigameters,
    AstronomicalUnits,
    LightYears,
    Parsecs,
    UsSurveyFeet,
    UsSurveyInches,
    UsSurveyYards,
    UsSurveyMiles,
}

impl DrawingUnits {
    /// Maps an `$INSUNITS` code (`1..=24`); `0` and unknown codes yield `None`.
    pub(crate) const fn from_insunits(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Inches),
            2 => Some(Self::Feet),
            3 => Some(Self::Miles),
            4 => Some(Self::Millimeters),
            5 => Some(Self::Centimeters),
            6 => Some(Self::Meters),
            7 => Some(Self::Kilometers),
            8 => Some(Self::Microinches),
            9 => Some(Self::Mils),
            10 => Some(Self::Yards),
            11 => Some(Self::Angstroms),
            12 => Some(Self::Nanometers),
            13 => Some(Self::Microns),
            14 => Some(Self::Decimeters),
            15 => Some(Self::Decameters),
            16 => Some(Self::Hectometers),
            17 => Some(Self::Gigameters),
            18 => Some(Self::AstronomicalUnits),
            19 => Some(Self::LightYears),
            20 => Some(Self::Parsecs),
            21 => Some(Self::UsSurveyFeet),
            22 => Some(Self::UsSurveyInches),
            23 => Some(Self::UsSurveyYards),
            24 => Some(Self::UsSurveyMiles),
            _ => None,
        }
    }

    /// Maps `$MEASUREMENT` (`0` = imperial inches, `1` = metric millimetres).
    pub(crate) const fn from_measurement(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Inches),
            1 => Some(Self::Millimeters),
            _ => None,
        }
    }

    /// Resolves `(units, neutral_system, mm_per_unit)` from `$INSUNITS` then `$MEASUREMENT`.
    pub(crate) fn resolve(
        insunits: Option<i64>,
        measurement: Option<i64>,
    ) -> (Self, Option<UnitSystem>, f64) {
        if let Some(code) = insunits {
            if let Some(u) = Self::from_insunits(code) {
                return (u, u.unit_system(), u.mm_scale());
            }
        }
        if let Some(code) = measurement {
            if let Some(u) = Self::from_measurement(code) {
                return (u, u.unit_system(), u.mm_scale());
            }
        }
        (Self::Unstated, None, 1.0)
    }

    /// Conversion factor from drawing units to canonical `cadmpeg-ir` millimetres.
    pub(crate) const fn mm_scale(self) -> f64 {
        use cadmpeg_ir::design::units::UnitSymbol::{Cm, Ft, In, Km, Mi, Mm, Um, Yd, M};
        match self {
            Self::Unstated | Self::Millimeters => Mm.canonical().0,
            Self::Inches => In.canonical().0,
            Self::Feet => Ft.canonical().0,
            Self::Miles => Mi.canonical().0,
            Self::Centimeters => Cm.canonical().0,
            Self::Meters => M.canonical().0,
            Self::Kilometers => Km.canonical().0,
            Self::Microinches => In.canonical().0 / 1_000_000.0,
            Self::Mils => In.canonical().0 / 1_000.0,
            Self::Yards => Yd.canonical().0,
            Self::Angstroms => MM_PER_ANGSTROM,
            Self::Nanometers => MM_PER_NANOMETER,
            Self::Microns => Um.canonical().0,
            Self::Decimeters => 100.0,
            Self::Decameters => 10_000.0,
            Self::Hectometers => 100_000.0,
            Self::Gigameters => 1.0e12,
            Self::AstronomicalUnits => 1.495_978_707e14,
            Self::LightYears => 9.460_730_472_580_8e18,
            Self::Parsecs => 3.085_677_581_491_367e19,
            Self::UsSurveyFeet => {
                1200.0 / 3937.0 * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
            }
            Self::UsSurveyInches => {
                100.0 / 3937.0 * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
            }
            Self::UsSurveyYards => {
                3600.0 / 3937.0 * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
            }
            Self::UsSurveyMiles => {
                5280.0 * 1200.0 / 3937.0
                    * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
            }
        }
    }

    /// Canonical `UnitSystem` when an exact neutral symbol exists.
    pub(crate) fn unit_system(self) -> Option<UnitSystem> {
        let sym = match self {
            Self::Inches => UnitSymbol::In,
            Self::Feet => UnitSymbol::Ft,
            Self::Miles => UnitSymbol::Mi,
            Self::Millimeters => UnitSymbol::Mm,
            Self::Centimeters => UnitSymbol::Cm,
            Self::Meters => UnitSymbol::M,
            Self::Kilometers => UnitSymbol::Km,
            Self::Yards => UnitSymbol::Yd,
            Self::Nanometers => UnitSymbol::Nm,
            Self::Microns => UnitSymbol::Um,
            _ => return None,
        };
        Some(UnitSystem::new(sym))
    }
}

/// Computes the orthonormal `(ax, ay, az)` OCS basis from `extrusion` using the
/// published `AutoCAD` Arbitrary Axis Algorithm.
///
/// Returns `None` when `extrusion` is zero-length or contains non-finite
/// components so callers can emit a structured loss instead of silently
/// producing NaN coordinates.
pub(crate) fn arbitrary_axis_frame(extrusion: [f64; 3]) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let az = normalize(extrusion)?;
    let ref_axis = if az[0].abs() < AAA_THRESHOLD && az[1].abs() < AAA_THRESHOLD {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let ax = normalize(cross(ref_axis, az))?;
    let ay = normalize(cross(az, ax))?;
    Some((ax, ay, az))
}

/// Converts a planar point in OCS drawing units into WCS drawing units.
pub(crate) fn ocs_to_wcs(point_ocs: [f64; 3], extrusion: [f64; 3]) -> Option<[f64; 3]> {
    let (ax, ay, az) = arbitrary_axis_frame(extrusion)?;
    let p = [
        point_ocs[0] * ax[0] + point_ocs[1] * ay[0] + point_ocs[2] * az[0],
        point_ocs[0] * ax[1] + point_ocs[1] * ay[1] + point_ocs[2] * az[1],
        point_ocs[0] * ax[2] + point_ocs[1] * ay[2] + point_ocs[2] * az[2],
    ];
    all_finite(p).then_some(p)
}

/// Converts a planar OCS point into WCS millimetres.
pub(crate) fn ocs_to_wcs_mm(
    point_ocs: [f64; 3],
    extrusion: [f64; 3],
    mm_per_unit: f64,
) -> Option<[f64; 3]> {
    wcs_to_mm(ocs_to_wcs(point_ocs, extrusion)?, mm_per_unit)
}

/// Scales a WCS point from drawing units into millimetres.
pub(crate) fn wcs_to_mm(point_wcs: [f64; 3], mm_per_unit: f64) -> Option<[f64; 3]> {
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return None;
    }
    let p = [
        point_wcs[0] * mm_per_unit,
        point_wcs[1] * mm_per_unit,
        point_wcs[2] * mm_per_unit,
    ];
    all_finite(p).then_some(p)
}

/// Exact circular arc decoded from a 2D OCS segment with nonzero bulge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BulgeArc {
    pub(crate) circle: CircleCurve,
    pub(crate) start_param: f64,
    pub(crate) end_param: f64,
    pub(crate) start_wcs: [f64; 3],
    pub(crate) end_wcs: [f64; 3],
}

/// Converts a 2D OCS segment `p0 -> p1` at `elevation` with `bulge` into an
/// exact WCS [`CircleCurve`] in millimetres.
pub(crate) fn bulge_arc_to_wcs_mm(
    p0_ocs: [f64; 2],
    p1_ocs: [f64; 2],
    elevation: f64,
    extrusion: [f64; 3],
    bulge: f64,
    mm_per_unit: f64,
) -> Option<BulgeArc> {
    if !bulge.is_finite()
        || bulge == 0.0
        || !elevation.is_finite()
        || !mm_per_unit.is_finite()
        || mm_per_unit <= 0.0
    {
        return None;
    }
    let dx = p1_ocs[0] - p0_ocs[0];
    let dy = p1_ocs[1] - p0_ocs[1];
    let chord = dx.portable_hypot(dy);
    if !chord.is_finite() || chord <= 0.0 {
        return None;
    }
    let abs_b = bulge.abs();
    let radius_ocs = chord * (1.0 + abs_b * abs_b) / (4.0 * abs_b);
    let radius_mm = radius_ocs * mm_per_unit;
    if !radius_mm.is_finite() || radius_mm <= 0.0 {
        return None;
    }
    let sweep = (4.0 * bulge.portable_atan()).abs();
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let offset = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let mx = 0.5 * (p0_ocs[0] + p1_ocs[0]);
    let my = 0.5 * (p0_ocs[1] + p1_ocs[1]);
    let lx = -dy / chord;
    let ly = dx / chord;
    let center_ocs = [mx + offset * lx, my + offset * ly, elevation];

    let start_wcs = ocs_to_wcs_mm([p0_ocs[0], p0_ocs[1], elevation], extrusion, mm_per_unit)?;
    let end_wcs = ocs_to_wcs_mm([p1_ocs[0], p1_ocs[1], elevation], extrusion, mm_per_unit)?;
    let center_wcs = ocs_to_wcs_mm(center_ocs, extrusion, mm_per_unit)?;

    let (_, _, az) = arbitrary_axis_frame(extrusion)?;
    let axis = if bulge > 0.0 {
        Vector3::new(az[0], az[1], az[2])
    } else {
        Vector3::new(-az[0], -az[1], -az[2])
    };
    let rx = start_wcs[0] - center_wcs[0];
    let ry = start_wcs[1] - center_wcs[1];
    let rz = start_wcs[2] - center_wcs[2];
    let rlen = (rx * rx + ry * ry + rz * rz).sqrt();
    if !rlen.is_finite() || rlen <= 0.0 {
        return None;
    }
    let ref_dir = Vector3::new(rx / rlen, ry / rlen, rz / rlen);
    let circle = CircleCurve::try_new(
        Point3::new(center_wcs[0], center_wcs[1], center_wcs[2]),
        axis,
        ref_dir,
        radius_mm,
    )
    .ok()?;
    Some(BulgeArc {
        circle,
        start_param: 0.0,
        end_param: sweep,
        start_wcs,
        end_wcs,
    })
}

/// Builds the affine placement transform for a DXF `INSERT` occurrence:
/// `ins_pt_wcs + R_ocs * R_z(rotation) * (scale * (q - base_point)) + grid_offset_wcs`.
///
/// Supports negative scales (reflections) directly via the 3×4 affine matrix.
pub(crate) fn build_insert_transform(
    ins_pt_ocs: [f64; 3],
    base_point: [f64; 3],
    scale: [f64; 3],
    rotation_rad: f64,
    extrusion: [f64; 3],
    cell_offset_ocs: [f64; 2],
    mm_per_unit: f64,
) -> Option<Transform> {
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 || !rotation_rad.is_finite() {
        return None;
    }
    if !all_finite(ins_pt_ocs)
        || !all_finite(base_point)
        || !all_finite(scale)
        || !all_finite(extrusion)
        || !cell_offset_ocs[0].is_finite()
        || !cell_offset_ocs[1].is_finite()
    {
        return None;
    }
    let (ax, ay, az) = arbitrary_axis_frame(extrusion)?;
    let (s, c) = rotation_rad.portable_sin_cos();
    let rx = [
        c * ax[0] + s * ay[0],
        c * ax[1] + s * ay[1],
        c * ax[2] + s * ay[2],
    ];
    let ry = [
        -s * ax[0] + c * ay[0],
        -s * ax[1] + c * ay[1],
        -s * ax[2] + c * ay[2],
    ];
    let col0 = [rx[0] * scale[0], rx[1] * scale[0], rx[2] * scale[0]];
    let col1 = [ry[0] * scale[1], ry[1] * scale[1], ry[2] * scale[1]];
    let col2 = [az[0] * scale[2], az[1] * scale[2], az[2] * scale[2]];

    let ins_wcs = ocs_to_wcs(ins_pt_ocs, extrusion)?;
    let grid_wcs = [
        rx[0] * cell_offset_ocs[0] + ry[0] * cell_offset_ocs[1],
        rx[1] * cell_offset_ocs[0] + ry[1] * cell_offset_ocs[1],
        rx[2] * cell_offset_ocs[0] + ry[2] * cell_offset_ocs[1],
    ];
    let tx = (ins_wcs[0] + grid_wcs[0]
        - (col0[0] * base_point[0] + col1[0] * base_point[1] + col2[0] * base_point[2]))
        * mm_per_unit;
    let ty = (ins_wcs[1] + grid_wcs[1]
        - (col0[1] * base_point[0] + col1[1] * base_point[1] + col2[1] * base_point[2]))
        * mm_per_unit;
    let tz = (ins_wcs[2] + grid_wcs[2]
        - (col0[2] * base_point[0] + col1[2] * base_point[1] + col2[2] * base_point[2]))
        * mm_per_unit;

    Transform::affine([
        [col0[0], col1[0], col2[0], tx],
        [col0[1], col1[1], col2[1], ty],
        [col0[2], col1[2], col2[2], tz],
    ])
}

/// Builds a 3D frame transform placing an entity's local XY plane at `origin_ocs`
/// with extrusion `extrusion` (in canonical millimetres).
pub(crate) fn ocs_plane_transform_mm(
    origin_ocs: [f64; 3],
    extrusion: [f64; 3],
    mm_per_unit: f64,
) -> Option<Transform> {
    let (ax, ay, az) = arbitrary_axis_frame(extrusion)?;
    let origin = ocs_to_wcs_mm(origin_ocs, extrusion, mm_per_unit)?;
    Transform::affine([
        [ax[0], ay[0], az[0], origin[0]],
        [ax[1], ay[1], az[1], origin[1]],
        [ax[2], ay[2], az[2], origin[2]],
    ])
}

pub(crate) fn all_finite(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    if !all_finite(v) {
        return None;
    }
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len < MIN_NORM {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}
