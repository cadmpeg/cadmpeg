// SPDX-License-Identifier: Apache-2.0
//! Shared coordinate-system and drawing-unit helpers for `AutoCAD` `.dwg`.
//!
//! All decoder slices convert planar Object Coordinate System (OCS) points and
//! directions through [`arbitrary_axis_frame`] and scale drawing units to
//! millimetres through [`DrawingUnits`].

use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};

/// Millimetres per angstrom.
const MM_PER_ANGSTROM: f64 = 1.0e-7;

/// Threshold used by the `AutoCAD` arbitrary-axis rule (`1 / 64`).
const AAA_THRESHOLD: f64 = 1.0 / 64.0;

/// Minimum vector length accepted as a valid extrusion direction.
const MIN_NORM: f64 = 1.0e-12;

/// `AutoCAD` drawing length unit resolved from `INSUNITS`, else `MEASUREMENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DrawingUnits {
    /// Neither `INSUNITS` (nonzero) nor `MEASUREMENT` was stated.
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
    /// Maps an `INSUNITS` code (`1..=24`); `0` and unknown codes yield `None`.
    pub(crate) const fn from_insunits(code: u16) -> Option<Self> {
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

    /// Maps `MEASUREMENT` (`0` = imperial inches, `1` = metric millimetres).
    pub(crate) const fn from_measurement(code: i16) -> Option<Self> {
        match code {
            0 => Some(Self::Inches),
            1 => Some(Self::Millimeters),
            _ => None,
        }
    }

    /// Resolves drawing units from `INSUNITS`, falling back to `MEASUREMENT`,
    /// else [`Self::Unstated`]. Returns `(units, neutral_system, mm_per_unit, unstated)`.
    pub(crate) fn resolve(
        insunits: Option<u16>,
        measurement: Option<i16>,
    ) -> (Self, Option<UnitSystem>, f64, bool) {
        if let Some(code) = insunits {
            if let Some(units) = Self::from_insunits(code) {
                return (units, units.unit_system(), units.mm_scale(), false);
            }
        }
        if let Some(code) = measurement {
            if let Some(units) = Self::from_measurement(code) {
                return (units, units.unit_system(), units.mm_scale(), false);
            }
        }
        (Self::Unstated, None, 1.0, true)
    }

    /// Exact conversion factor from this drawing unit to millimetres.
    pub(crate) const fn mm_scale(self) -> f64 {
        match self {
            Self::Unstated | Self::Millimeters => UnitSymbol::Mm.canonical().0,
            Self::Inches => UnitSymbol::In.canonical().0,
            Self::Feet => UnitSymbol::Ft.canonical().0,
            Self::Miles => UnitSymbol::Mi.canonical().0,
            Self::Centimeters => UnitSymbol::Cm.canonical().0,
            Self::Meters => UnitSymbol::M.canonical().0,
            Self::Kilometers => UnitSymbol::Km.canonical().0,
            Self::Microinches => UnitSymbol::In.canonical().0 / 1_000_000.0,
            Self::Mils => UnitSymbol::In.canonical().0 / 1_000.0,
            Self::Yards => UnitSymbol::Yd.canonical().0,
            Self::Angstroms => MM_PER_ANGSTROM,
            Self::Nanometers => UnitSymbol::Nm.canonical().0,
            Self::Microns => UnitSymbol::Um.canonical().0,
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

    /// Canonical CADIR [`UnitSystem`] when an exact neutral symbol exists.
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

    /// Short human-readable unit label for document attributes.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Unstated => "unstated",
            Self::Inches => "inches",
            Self::Feet => "feet",
            Self::Miles => "miles",
            Self::Millimeters => "millimeters",
            Self::Centimeters => "centimeters",
            Self::Meters => "meters",
            Self::Kilometers => "kilometers",
            Self::Microinches => "microinches",
            Self::Mils => "mils",
            Self::Yards => "yards",
            Self::Angstroms => "angstroms",
            Self::Nanometers => "nanometers",
            Self::Microns => "microns",
            Self::Decimeters => "decimeters",
            Self::Decameters => "decameters",
            Self::Hectometers => "hectometers",
            Self::Gigameters => "gigameters",
            Self::AstronomicalUnits => "astronomical_units",
            Self::LightYears => "light_years",
            Self::Parsecs => "parsecs",
            Self::UsSurveyFeet => "us_survey_feet",
            Self::UsSurveyInches => "us_survey_inches",
            Self::UsSurveyYards => "us_survey_yards",
            Self::UsSurveyMiles => "us_survey_miles",
        }
    }
}

/// Computes the orthonormal `(ax, ay, az)` OCS basis from an extrusion vector
/// using the `AutoCAD` arbitrary-axis rule. Falls back to WCS identity when
/// `extrusion` is degenerate or non-finite.
pub(crate) fn arbitrary_axis_frame(extrusion: [f64; 3]) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let Some(az) = normalize(extrusion) else {
        return ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    };
    let ref_axis = if az[0].abs() < AAA_THRESHOLD && az[1].abs() < AAA_THRESHOLD {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let Some(ax) = normalize(cross(ref_axis, az)) else {
        return ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    };
    let ay = normalize(cross(az, ax)).unwrap_or([0.0, 1.0, 0.0]);
    (ax, ay, az)
}

/// Converts a planar point in OCS drawing units into WCS drawing units.
pub(crate) fn ocs_to_wcs(point_ocs: [f64; 3], extrusion: [f64; 3]) -> [f64; 3] {
    let (ax, ay, az) = arbitrary_axis_frame(extrusion);
    [
        point_ocs[0] * ax[0] + point_ocs[1] * ay[0] + point_ocs[2] * az[0],
        point_ocs[0] * ax[1] + point_ocs[1] * ay[1] + point_ocs[2] * az[1],
        point_ocs[0] * ax[2] + point_ocs[1] * ay[2] + point_ocs[2] * az[2],
    ]
}

/// Converts a direction in OCS into a WCS direction (without scaling).
pub(crate) fn ocs_dir_to_wcs(dir_ocs: [f64; 3], extrusion: [f64; 3]) -> [f64; 3] {
    ocs_to_wcs(dir_ocs, extrusion)
}

/// Converts a planar OCS point into WCS millimetres.
pub(crate) fn ocs_to_wcs_mm(
    point_ocs: [f64; 3],
    extrusion: [f64; 3],
    mm_per_unit: f64,
) -> [f64; 3] {
    wcs_to_mm(ocs_to_wcs(point_ocs, extrusion), mm_per_unit)
}

/// Scales a WCS point from drawing units into millimetres.
pub(crate) fn wcs_to_mm(point_wcs: [f64; 3], mm_per_unit: f64) -> [f64; 3] {
    [
        point_wcs[0] * mm_per_unit,
        point_wcs[1] * mm_per_unit,
        point_wcs[2] * mm_per_unit,
    ]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let v = cadmpeg_ir::math::Vector3::new(a[0], a[1], a[2])
        .cross(cadmpeg_ir::math::Vector3::new(b[0], b[1], b[2]));
    [v.x, v.y, v.z]
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
        return None;
    }
    let len = libm::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    if !len.is_finite() || len < MIN_NORM {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    #[test]
    fn arbitrary_axis_frame_matches_world_and_tilted_extrusion() {
        let (ax, ay, az) = arbitrary_axis_frame([0.0, 0.0, 1.0]);
        assert_eq!(
            (ax, ay, az),
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
        );

        let (nx, ny, nz) = arbitrary_axis_frame([0.0, 0.0, -1.0]);
        assert!((dot(nx, ny)).abs() < 1e-12);
        assert!((dot(nx, nz)).abs() < 1e-12);
        assert!((dot(ny, nz)).abs() < 1e-12);
        assert!((nx[0] + 1.0).abs() < 1e-12);
        assert!((ny[1] - 1.0).abs() < 1e-12);

        let (tx, ty, tz) = arbitrary_axis_frame([1.0, 0.0, 0.0]);
        assert!((tx[1] - 1.0).abs() < 1e-12);
        assert!((ty[2] - 1.0).abs() < 1e-12);
        assert!((tz[0] - 1.0).abs() < 1e-12);

        let pt = ocs_to_wcs_mm([1.0, 2.0, 3.0], [1.0, 0.0, 0.0], 25.4);
        assert!((pt[0] - 76.2).abs() < 1e-9);
        assert!((pt[1] - 25.4).abs() < 1e-9);
        assert!((pt[2] - 50.8).abs() < 1e-9);

        let dir = ocs_dir_to_wcs([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        assert!((dir[2] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn resolves_units_with_insunits_then_measurement_fallback() {
        let (u, sys, scale, unstated) = DrawingUnits::resolve(Some(4), Some(0));
        assert_eq!(u, DrawingUnits::Millimeters);
        assert_eq!(sys.map(|s| s.length), Some(UnitSymbol::Mm));
        assert_eq!(scale, 1.0);
        assert!(!unstated);

        let (u, sys, scale, unstated) = DrawingUnits::resolve(Some(0), Some(0));
        assert_eq!(u, DrawingUnits::Inches);
        assert_eq!(sys.map(|s| s.length), Some(UnitSymbol::In));
        assert_eq!(scale, 25.4);
        assert!(!unstated);

        let (u, sys, scale, unstated) = DrawingUnits::resolve(None, None);
        assert_eq!(u, DrawingUnits::Unstated);
        assert!(sys.is_none());
        assert_eq!(scale, 1.0);
        assert!(unstated);
    }
}
