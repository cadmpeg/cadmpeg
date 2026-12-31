// SPDX-License-Identifier: Apache-2.0
//! Unit normalization, frame/reference-point handling, source/basis tracking,
//! owner-swap checks, and directional thermal-expansion tensor evaluation for
//! mass and material properties.
//!
//! Canonical CADIR units are kilograms (`kg`), millimetres (`mm`), cubic
//! millimetres (`mm3`), kilograms per cubic millimetre (`kg/mm3`), kilogram
//! square millimetres (`kg.mm2`), kelvins (`K`), and reciprocal kelvins
//! (`K^-1`). Absent units, reference points, environment conditions, or tensor
//! components are never defaulted or replaced with zero.

use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::physics::material_data::{
    MaterialConditions, MaterialValue, TemperatureApplicability,
};
use cadmpeg_ir::physics::{
    PhysicsTarget, CUBIC_MM_PER_CUBIC_M, G_PER_CM3_TO_KG_PER_MM3, KG_MM2_PER_KG_M2,
    KG_PER_M3_TO_KG_PER_MM3,
};

use crate::report::BodyMeasures;
use crate::value::Quantity;

/// Unit of mass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MassUnit {
    /// Kilograms (`kg`).
    Kilogram,
    /// Grams (`g`).
    Gram,
    /// Avoirdupois pounds (`lb`).
    Pound,
}

impl MassUnit {
    /// Canonical factor converting a value in this unit to `kg`.
    #[must_use]
    pub const fn to_kg(self) -> f64 {
        match self {
            Self::Kilogram => UnitSymbol::Kg.canonical().0,
            Self::Gram => UnitSymbol::G.canonical().0,
            Self::Pound => UnitSymbol::Lb.canonical().0,
        }
    }

    /// Display symbol.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Kilogram => "kg",
            Self::Gram => "g",
            Self::Pound => "lb",
        }
    }
}

/// Unit of length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthUnit {
    /// Millimetres (`mm`).
    Millimetre,
    /// Metres (`m`).
    Metre,
    /// Centimetres (`cm`).
    Centimetre,
    /// International inches (`in`).
    Inch,
}

impl LengthUnit {
    /// Canonical factor converting a value in this unit to `mm`.
    #[must_use]
    pub const fn to_mm(self) -> f64 {
        match self {
            Self::Millimetre => UnitSymbol::Mm.canonical().0,
            Self::Metre => UnitSymbol::M.canonical().0,
            Self::Centimetre => UnitSymbol::Cm.canonical().0,
            Self::Inch => UnitSymbol::In.canonical().0,
        }
    }

    /// Display symbol.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Millimetre => "mm",
            Self::Metre => "m",
            Self::Centimetre => "cm",
            Self::Inch => "in",
        }
    }
}

/// Unit of volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeUnit {
    /// Cubic millimetres (`mm3`).
    CubicMillimetre,
    /// Cubic metres (`m3`).
    CubicMetre,
    /// Cubic centimetres (`cm3`).
    CubicCentimetre,
    /// Cubic inches (`in3`).
    CubicInch,
}

impl VolumeUnit {
    /// Canonical factor converting a value in this unit to `mm3`.
    #[must_use]
    pub const fn to_mm3(self) -> f64 {
        let inch = UnitSymbol::In.canonical().0;
        match self {
            Self::CubicMillimetre => 1.0,
            Self::CubicMetre => CUBIC_MM_PER_CUBIC_M,
            Self::CubicCentimetre => 1.0e3,
            Self::CubicInch => inch * inch * inch,
        }
    }

    /// Display symbol.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::CubicMillimetre => "mm3",
            Self::CubicMetre => "m3",
            Self::CubicCentimetre => "cm3",
            Self::CubicInch => "in3",
        }
    }
}

/// Unit of mass density.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DensityUnit {
    /// Kilograms per cubic millimetre (`kg/mm3`, canonical CADIR unit).
    KgPerMm3,
    /// Kilograms per cubic metre (`kg/m3`).
    KgPerM3,
    /// Grams per cubic centimetre (`g/cm3`).
    GPerCm3,
    /// Kilograms per cubic inch (`kg/in3`).
    KgPerIn3,
    /// Pounds per cubic inch (`lb/in3`).
    LbPerIn3,
}

/// Minimum positional tolerance when comparing inertia reference points (`mm`).
const MIN_REFERENCE_POINT_TOLERANCE_MM: f64 = 1.0e-9;

impl DensityUnit {
    /// Canonical factor converting a value in this unit to `kg/mm3`.
    #[must_use]
    pub const fn to_kg_per_mm3(self) -> f64 {
        let inch = UnitSymbol::In.canonical().0;
        let in3 = inch * inch * inch;
        match self {
            Self::KgPerMm3 => 1.0,
            Self::KgPerM3 => KG_PER_M3_TO_KG_PER_MM3,
            Self::GPerCm3 => G_PER_CM3_TO_KG_PER_MM3,
            Self::KgPerIn3 => 1.0 / in3,
            Self::LbPerIn3 => UnitSymbol::Lb.canonical().0 / in3,
        }
    }

    /// Display symbol.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::KgPerMm3 => "kg/mm3",
            Self::KgPerM3 => "kg/m3",
            Self::GPerCm3 => "g/cm3",
            Self::KgPerIn3 => "kg/in3",
            Self::LbPerIn3 => "lb/in3",
        }
    }
}

/// Unit of moment of inertia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InertiaUnit {
    /// Kilogram square millimetres (`kg.mm2`, canonical CADIR unit).
    KgMm2,
    /// Kilogram square metres (`kg.m2`).
    KgM2,
    /// Kilogram square centimetres (`kg.cm2`).
    KgCm2,
    /// Gram square centimetres (`g.cm2`).
    GCm2,
}

impl InertiaUnit {
    /// Canonical factor converting a value in this unit to `kg.mm2`.
    #[must_use]
    pub const fn to_kg_mm2(self) -> f64 {
        match self {
            Self::KgMm2 => 1.0,
            Self::KgM2 => KG_MM2_PER_KG_M2,
            Self::KgCm2 => 100.0,
            Self::GCm2 => 0.1,
        }
    }

    /// Display symbol.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::KgMm2 => "kg.mm2",
            Self::KgM2 => "kg.m2",
            Self::KgCm2 => "kg.cm2",
            Self::GCm2 => "g.cm2",
        }
    }
}

/// Convert degrees Celsius to kelvins.
#[must_use]
pub fn celsius_to_kelvin(celsius: f64) -> f64 {
    celsius + 273.15
}

/// Convert kelvins to degrees Celsius.
#[must_use]
pub fn kelvin_to_celsius(kelvin: f64) -> f64 {
    kelvin - 273.15
}

/// Identity 3x3 rotation matrix.
pub const IDENTITY_FRAME: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Right-handed rotation matrix about the +Z axis by `radians`.
#[must_use]
pub fn rotation_z(radians: f64) -> [[f64; 3]; 3] {
    let (s, c) = radians.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// Symmetric 3x3 tensor stored as `[xx, yy, zz, xy, yz, zx]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SymmetricTensor3 {
    /// Symmetric components `[xx, yy, zz, xy, yz, zx]`.
    pub entries: [f64; 6],
}

impl SymmetricTensor3 {
    /// Construct a diagonal tensor `[xx, yy, zz, 0, 0, 0]`.
    #[must_use]
    pub const fn diagonal(xx: f64, yy: f64, zz: f64) -> Self {
        Self {
            entries: [xx, yy, zz, 0.0, 0.0, 0.0],
        }
    }

    /// Expand to a full 3x3 matrix.
    #[must_use]
    pub const fn as_matrix(self) -> [[f64; 3]; 3] {
        let [xx, yy, zz, xy, yz, zx] = self.entries;
        [[xx, xy, zx], [xy, yy, yz], [zx, yz, zz]]
    }

    /// Diagonal entries `[xx, yy, zz]`.
    #[must_use]
    pub const fn diagonal_entries(self) -> [f64; 3] {
        [self.entries[0], self.entries[1], self.entries[2]]
    }

    /// Transform this tensor by an orthogonal rotation `rot` (`rot * T * rot^T`).
    #[must_use]
    pub fn rotate(self, rot: [[f64; 3]; 3]) -> Self {
        let m = self.as_matrix();
        let mut out = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let mut sum = 0.0;
                for a in 0..3 {
                    for b in 0..3 {
                        sum += rot[i][a] * m[a][b] * rot[j][b];
                    }
                }
                out[i][j] = sum;
            }
        }
        Self {
            entries: [
                out[0][0], out[1][1], out[2][2], out[0][1], out[1][2], out[2][0],
            ],
        }
    }

    /// Apply the parallel-axis theorem from the centroid to a reference point,
    /// where `offset_mm = centroid - reference_point`.
    #[must_use]
    pub fn parallel_axis_shift(self, mass_kg: f64, offset_mm: [f64; 3]) -> Self {
        let [dx, dy, dz] = offset_mm;
        let d2 = dx * dx + dy * dy + dz * dz;
        let [xx, yy, zz, xy, yz, zx] = self.entries;
        Self {
            entries: [
                xx + mass_kg * (d2 - dx * dx),
                yy + mass_kg * (d2 - dy * dy),
                zz + mass_kg * (d2 - dz * dz),
                xy - mass_kg * dx * dy,
                yz - mass_kg * dy * dz,
                zx - mass_kg * dz * dx,
            ],
        }
    }

    /// The principal values, smallest first, and the unit axis of each. The
    /// axes are a right-handed frame.
    #[must_use]
    pub fn principal(self) -> ([f64; 3], [[f64; 3]; 3]) {
        let eigen = crate::eigen::symmetric_eigen(self.as_matrix());
        let [first, second, _] = eigen.vectors;
        (
            eigen.values,
            [first, second, cadmpeg_ir::math::array::cross(first, second)],
        )
    }

    /// Maximum absolute component-wise difference between two tensors.
    #[must_use]
    pub fn max_abs_diff(self, other: Self) -> f64 {
        self.entries
            .iter()
            .zip(other.entries)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max)
    }
}

/// Reference point about which an inertia tensor is expressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InertiaReference {
    /// About the target's center of mass.
    Centroid,
    /// About a specific point `[x, y, z]` in millimetres (for example, the parent origin `[0, 0, 0]`).
    Point([f64; 3]),
}

impl InertiaReference {
    /// Whether two reference points describe the same location within `tol_mm`.
    #[must_use]
    pub fn matches(self, other: Self, tol_mm: f64) -> bool {
        match (self, other) {
            (Self::Centroid, Self::Centroid) => true,
            (Self::Point(a), Self::Point(b)) => {
                (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]) <= tol_mm
            }
            _ => false,
        }
    }
}

/// Provenance basis of a mass or inertia property value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyBasis {
    /// Validation value written with the bodies for transfer checking.
    Validation,
    /// Cached result of an earlier computation that may be stale after edits.
    Cache,
    /// User- or source-specified value asserted independently of geometry.
    Specified,
    /// Freshly computed from decoded geometry and current material density.
    Computed,
}

/// Stated mass or geometric property value preserving its original unit, frame,
/// reference point, and optional components (never replacing missing values
/// with zero).
#[derive(Debug, Clone, PartialEq)]
pub enum MassPropertyValue {
    /// Mass value with optional unit.
    Mass {
        /// Numeric value in `unit`.
        value: f64,
        /// Original declared unit, or `None` when missing.
        unit: Option<MassUnit>,
    },
    /// Enclosed volume with optional unit.
    Volume {
        /// Numeric value in `unit`.
        value: f64,
        /// Original declared unit, or `None` when missing.
        unit: Option<VolumeUnit>,
    },
    /// Center of mass coordinates with optional length unit.
    Centroid {
        /// Coordinates `[x, y, z]` in `unit`.
        value: [f64; 3],
        /// Original declared unit, or `None` when missing.
        unit: Option<LengthUnit>,
    },
    /// Symmetric inertia tensor `[xx, yy, zz, xy, yz, zx]` with optional unit,
    /// reference point, and axis frame.
    Inertia {
        /// Symmetric entries; `None` marks a missing component.
        tensor: [Option<f64>; 6],
        /// Original declared unit, or `None` when missing.
        unit: Option<InertiaUnit>,
        /// Reference point about which the tensor is stated.
        reference: InertiaReference,
        /// Orthonormal axis frame in which the tensor components are expressed.
        frame: [[f64; 3]; 3],
    },
}

/// A supplied/asserted mass property carrying its owner, source, basis,
/// original unit/frame/reference point, and optional material/environment
/// conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct MassPropertyAssertion {
    /// Stable record identifier for this assertion.
    pub id: String,
    /// Owning model entity (definition, occurrence, or body).
    pub owner: PhysicsTarget,
    /// Attribution string identifying the property source.
    pub source: Option<String>,
    /// Basis of the stated value.
    pub basis: PropertyBasis,
    /// Stated value with original unit/frame/reference point.
    pub value: MassPropertyValue,
    /// Optional material applicability conditions.
    pub conditions: Option<MaterialConditions>,
    /// Optional environment reference identifier.
    pub environment_ref: Option<String>,
    /// Optional query temperature in kelvins when evaluating temperature-dependent data.
    pub query_temperature_k: Option<f64>,
}

/// Freshly computed mass properties for one target in canonical CADIR units.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedMassProperties {
    /// Owning model entity.
    pub owner: PhysicsTarget,
    /// Enclosed volume in `mm3`.
    pub volume_mm3: f64,
    /// Material density in `kg/mm3`.
    pub density_kg_per_mm3: f64,
    /// Mass in `kg`.
    pub mass_kg: f64,
    /// Centroid in `mm` in `frame`.
    pub centroid_mm: [f64; 3],
    /// Centroidal inertia tensor in `kg.mm2` expressed in `frame`.
    pub centroidal_inertia_kg_mm2: SymmetricTensor3,
    /// Axis frame of the computed centroid and inertia tensor.
    pub frame: [[f64; 3]; 3],
    /// Reference point of `centroidal_inertia_kg_mm2`.
    pub reference: InertiaReference,
    /// Temperature in kelvins at which the material density applies, if stated.
    pub temperature_k: Option<f64>,
}

impl ComputedMassProperties {
    /// Compute canonical mass properties for a uniform axis-aligned cuboid
    /// with edge lengths `[lx, ly, lz]` in `mm`, centroid `centroid_mm`, and
    /// density in `kg/m3`.
    #[must_use]
    pub fn for_box(
        owner: PhysicsTarget,
        edges_mm: [f64; 3],
        centroid_mm: [f64; 3],
        density_kg_per_m3: f64,
    ) -> Self {
        let [lx, ly, lz] = edges_mm;
        let volume_mm3 = lx * ly * lz;
        let density_kg_per_mm3 = density_kg_per_m3 * KG_PER_M3_TO_KG_PER_MM3;
        let mass_kg = volume_mm3 * density_kg_per_mm3;
        let ixx = mass_kg * (ly * ly + lz * lz) / 12.0;
        let iyy = mass_kg * (lx * lx + lz * lz) / 12.0;
        let izz = mass_kg * (lx * lx + ly * ly) / 12.0;
        Self {
            owner,
            volume_mm3,
            density_kg_per_mm3,
            mass_kg,
            centroid_mm,
            centroidal_inertia_kg_mm2: SymmetricTensor3::diagonal(ixx, iyy, izz),
            frame: IDENTITY_FRAME,
            reference: InertiaReference::Centroid,
            temperature_k: None,
        }
    }

    /// Build [`ComputedMassProperties`] from a measured [`BodyMeasures`] row
    /// and a density in `kg/m3`. Returns `None` when volume, centroid, or
    /// second moments are unavailable.
    #[must_use]
    pub fn from_body_measures(
        owner: PhysicsTarget,
        row: &BodyMeasures,
        density_kg_per_m3: f64,
        frame: [[f64; 3]; 3],
    ) -> Option<Self> {
        let volume_mm3 = match row.volume().as_ref()? {
            Quantity::Measured(m) => m.value().value.get(),
            Quantity::Unavailable(_) => return None,
        };
        let centroid_pt = match row.centroid().as_ref()? {
            Quantity::Measured(m) => m.value().value.get(),
            Quantity::Unavailable(_) => return None,
        };
        let second = match row.second_moments().as_ref()? {
            Quantity::Measured(m) => m.value().value.entries(),
            Quantity::Unavailable(_) => return None,
        };
        let density_kg_per_mm3 = density_kg_per_m3 * KG_PER_M3_TO_KG_PER_MM3;
        let mass_kg = volume_mm3 * density_kg_per_mm3;
        let trace = second[0] + second[1] + second[2];
        let centroidal_inertia_kg_mm2 = SymmetricTensor3 {
            entries: [
                density_kg_per_mm3 * (trace - second[0]),
                density_kg_per_mm3 * (trace - second[1]),
                density_kg_per_mm3 * (trace - second[2]),
                -density_kg_per_mm3 * second[3],
                -density_kg_per_mm3 * second[4],
                -density_kg_per_mm3 * second[5],
            ],
        };
        Some(Self {
            owner,
            volume_mm3,
            density_kg_per_mm3,
            mass_kg,
            centroid_mm: [centroid_pt.x, centroid_pt.y, centroid_pt.z],
            centroidal_inertia_kg_mm2,
            frame,
            reference: InertiaReference::Centroid,
            temperature_k: None,
        })
    }

    /// Return a copy whose inertia tensor is rotated by `rot` (`rot * I * rot^T`)
    /// and whose frame is updated by `rot`.
    #[must_use]
    pub fn rotated(mut self, rot: [[f64; 3]; 3]) -> Self {
        self.centroidal_inertia_kg_mm2 = self.centroidal_inertia_kg_mm2.rotate(rot);
        self.frame = mat_mul(rot, self.frame);
        self
    }

    /// Inertia tensor shifted to `reference` in `self.frame`.
    #[must_use]
    pub fn inertia_about(&self, reference: InertiaReference) -> SymmetricTensor3 {
        match reference {
            InertiaReference::Centroid => self.centroidal_inertia_kg_mm2,
            InertiaReference::Point(origin) => {
                let offset = [
                    self.centroid_mm[0] - origin[0],
                    self.centroid_mm[1] - origin[1],
                    self.centroid_mm[2] - origin[2],
                ];
                self.centroidal_inertia_kg_mm2
                    .parallel_axis_shift(self.mass_kg, offset)
            }
        }
    }
}

/// Outcome of comparing one [`MassPropertyAssertion`] against
/// [`ComputedMassProperties`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MassPropertyOutcome {
    /// Normalized values agree within tolerance and all metadata matches.
    Matched,
    /// Comparable assertion disagrees with computed value (for example, stale after a density edit).
    StaleOrInconsistent,
    /// Assertion has no declared unit; no comparison is invented.
    UnresolvedMissingUnit,
    /// Assertion and computed inertia tensors use different reference points.
    UnresolvedReferencePoint,
    /// Temperature-dependent data or environment condition is unresolved.
    UnresolvedCondition,
    /// Query temperature falls outside the declared applicability interval.
    OutsideApplicabilityInterval,
    /// One or more tensor components are missing; absent values never become zero.
    IncompleteTensor {
        /// Indices into `[xx, yy, zz, xy, yz, zx]` that are absent.
        missing_components: Vec<usize>,
    },
    /// Assertion owner does not match the computed target owner.
    OwnerMismatch,
}

/// Structured comparison report retaining original unit, basis, source, owner,
/// frame, reference point, and conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct MassPropertyComparison {
    /// Record identifier of the assertion.
    pub assertion_id: String,
    /// Owner recorded on the assertion.
    pub owner: PhysicsTarget,
    /// Attribution string identifying the assertion source.
    pub source: Option<String>,
    /// Basis of the assertion.
    pub basis: PropertyBasis,
    /// Original declared unit symbol, when present.
    pub original_unit: Option<&'static str>,
    /// Canonical unit symbol (`"kg"`, `"mm3"`, `"mm"`, `"kg.mm2"`).
    pub canonical_unit: &'static str,
    /// Frame retained from the assertion when applicable.
    pub frame: Option<[[f64; 3]; 3]>,
    /// Reference point retained from the assertion when applicable.
    pub reference: Option<InertiaReference>,
    /// Comparison outcome.
    pub outcome: MassPropertyOutcome,
    /// Absolute difference in canonical units when a comparison could be computed.
    pub abs_diff: Option<f64>,
    /// Human-readable explanation.
    pub message: String,
}

/// Compare an asserted mass property against freshly computed mass properties
/// without inventing units, conditions, reference-point matches, or zero tensor
/// entries.
#[must_use]
pub fn compare_mass_assertion(
    assertion: &MassPropertyAssertion,
    computed: &ComputedMassProperties,
    tolerance: f64,
) -> MassPropertyComparison {
    let base = |original_unit, canonical_unit, frame, reference, outcome, abs_diff, message| {
        MassPropertyComparison {
            assertion_id: assertion.id.clone(),
            owner: assertion.owner.clone(),
            source: assertion.source.clone(),
            basis: assertion.basis,
            original_unit,
            canonical_unit,
            frame,
            reference,
            outcome,
            abs_diff,
            message,
        }
    };
    let (original_unit, canonical_unit, frame, reference) = match &assertion.value {
        MassPropertyValue::Mass { unit, .. } => (unit.map(MassUnit::symbol), "kg", None, None),
        MassPropertyValue::Volume { unit, .. } => (unit.map(VolumeUnit::symbol), "mm3", None, None),
        MassPropertyValue::Centroid { unit, .. } => (
            unit.map(LengthUnit::symbol),
            "mm",
            Some(computed.frame),
            Some(InertiaReference::Centroid),
        ),
        MassPropertyValue::Inertia {
            unit,
            reference,
            frame,
            ..
        } => (
            unit.map(InertiaUnit::symbol),
            "kg.mm2",
            Some(*frame),
            Some(*reference),
        ),
    };

    if assertion.owner != computed.owner {
        return base(
            original_unit,
            canonical_unit,
            frame,
            reference,
            MassPropertyOutcome::OwnerMismatch,
            None,
            format!(
                "assertion '{}' belongs to {:?}, not {:?}",
                assertion.id, assertion.owner, computed.owner
            ),
        );
    }

    if let Some(conditions) = &assertion.conditions {
        let has_temp_condition = conditions.temperature.is_some()
            || conditions
                .temperature_range
                .is_some_and(|range| range.iter().any(Option::is_some));
        if has_temp_condition {
            match assertion.query_temperature_k.or(computed.temperature_k) {
                None => {
                    return base(
                        original_unit,
                        canonical_unit,
                        frame,
                        reference,
                        MassPropertyOutcome::UnresolvedCondition,
                        None,
                        "temperature-dependent property cannot be compared without a query temperature"
                            .to_owned(),
                    );
                }
                Some(query_k) => match conditions.temperature_applicability(query_k) {
                    TemperatureApplicability::InRange => {}
                    TemperatureApplicability::OutOfRange => {
                        return base(
                            original_unit,
                            canonical_unit,
                            frame,
                            reference,
                            MassPropertyOutcome::OutsideApplicabilityInterval,
                            None,
                            format!(
                                "query temperature {query_k} K lies outside declared applicability condition"
                            ),
                        );
                    }
                    TemperatureApplicability::Unresolved => {
                        return base(
                            original_unit,
                            canonical_unit,
                            frame,
                            reference,
                            MassPropertyOutcome::UnresolvedCondition,
                            None,
                            "declared temperature condition is unresolved or reversed".to_owned(),
                        );
                    }
                },
            }
        }
    }

    match &assertion.value {
        MassPropertyValue::Mass { value, unit } => {
            let Some(unit) = unit else {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::UnresolvedMissingUnit,
                    None,
                    "mass assertion lacks a unit; no comparison is invented".to_owned(),
                );
            };
            let normalized = value * unit.to_kg();
            let diff = (normalized - computed.mass_kg).abs();
            if diff <= tolerance {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::Matched,
                    Some(diff),
                    format!(
                        "mass matches ({normalized} kg vs computed {} kg)",
                        computed.mass_kg
                    ),
                )
            } else {
                let source = assertion.source.as_deref().unwrap_or("unspecified source");
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::StaleOrInconsistent,
                    Some(diff),
                    format!(
                        "mass assertion {normalized} kg from {source} is stale or inconsistent with computed {} kg (delta {diff} kg)",
                        computed.mass_kg
                    ),
                )
            }
        }
        MassPropertyValue::Volume { value, unit } => {
            let Some(unit) = unit else {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::UnresolvedMissingUnit,
                    None,
                    "volume assertion lacks a unit; no comparison is invented".to_owned(),
                );
            };
            let normalized = value * unit.to_mm3();
            let diff = (normalized - computed.volume_mm3).abs();
            if diff <= tolerance {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::Matched,
                    Some(diff),
                    format!(
                        "volume matches ({normalized} mm3 vs computed {} mm3)",
                        computed.volume_mm3
                    ),
                )
            } else {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::StaleOrInconsistent,
                    Some(diff),
                    format!(
                        "volume assertion {normalized} mm3 differs from computed {} mm3 (delta {diff} mm3)",
                        computed.volume_mm3
                    ),
                )
            }
        }
        MassPropertyValue::Centroid { value, unit } => {
            let Some(unit) = unit else {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::UnresolvedMissingUnit,
                    None,
                    "centroid assertion lacks a length unit; no comparison is invented".to_owned(),
                );
            };
            let scale = unit.to_mm();
            let normalized = [value[0] * scale, value[1] * scale, value[2] * scale];
            let diff = (normalized[0] - computed.centroid_mm[0])
                .hypot(normalized[1] - computed.centroid_mm[1])
                .hypot(normalized[2] - computed.centroid_mm[2]);
            if diff <= tolerance {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::Matched,
                    Some(diff),
                    format!(
                        "centroid matches ({normalized:?} mm vs computed {:?} mm)",
                        computed.centroid_mm
                    ),
                )
            } else {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::StaleOrInconsistent,
                    Some(diff),
                    format!(
                        "centroid assertion {normalized:?} mm differs from computed {:?} mm (delta {diff} mm)",
                        computed.centroid_mm
                    ),
                )
            }
        }
        MassPropertyValue::Inertia {
            tensor,
            unit,
            reference: decl_ref,
            frame: decl_frame,
        } => {
            let Some(unit) = unit else {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::UnresolvedMissingUnit,
                    None,
                    "inertia tensor assertion lacks a unit; no comparison is invented".to_owned(),
                );
            };
            let missing_components: Vec<usize> = tensor
                .iter()
                .enumerate()
                .filter_map(|(i, c)| c.is_none().then_some(i))
                .collect();
            if !missing_components.is_empty() {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::IncompleteTensor { missing_components },
                    None,
                    "inertia tensor is incomplete; absent components are never treated as zero"
                        .to_owned(),
                );
            }
            let [Some(xx), Some(yy), Some(zz), Some(xy), Some(yz), Some(zx)] = *tensor else {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::IncompleteTensor { missing_components },
                    None,
                    "inertia tensor is incomplete; absent components are never treated as zero"
                        .to_owned(),
                );
            };
            if !decl_ref.matches(
                computed.reference,
                tolerance.max(MIN_REFERENCE_POINT_TOLERANCE_MM),
            ) {
                return base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::UnresolvedReferencePoint,
                    None,
                    format!(
                        "inertia tensor reference point {decl_ref:?} differs from computed {:?}",
                        computed.reference
                    ),
                );
            }
            let scale = unit.to_kg_mm2();
            let normalized = SymmetricTensor3 {
                entries: [
                    xx * scale,
                    yy * scale,
                    zz * scale,
                    xy * scale,
                    yz * scale,
                    zx * scale,
                ],
            };
            // Express the asserted tensor in `computed.frame`: R_comp * R_decl^T * I_decl * R_decl * R_comp^T
            let rel_rot = mat_mul(computed.frame, transpose(*decl_frame));
            let in_computed_frame = normalized.rotate(rel_rot);
            let diff = in_computed_frame.max_abs_diff(computed.centroidal_inertia_kg_mm2);
            if diff <= tolerance {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::Matched,
                    Some(diff),
                    "inertia tensor matches after unit normalization and frame alignment"
                        .to_owned(),
                )
            } else {
                base(
                    original_unit,
                    canonical_unit,
                    frame,
                    reference,
                    MassPropertyOutcome::StaleOrInconsistent,
                    Some(diff),
                    format!("inertia tensor differs from computed tensor by {diff} kg.mm2"),
                )
            }
        }
    }
}

/// Input for evaluating a directional thermal expansion tensor under an
/// environment applicability interval and optional occurrence rotation.
#[derive(Debug, Clone, PartialEq)]
pub struct ThermalExpansionInput {
    /// Principal expansion coefficients `[a1, a2, a3]` in `K^-1`; `None` denotes an absent component.
    pub principal: [Option<f64>; 3],
    /// Orthonormal basis of the declared material axes in the part frame.
    pub basis: [[f64; 3]; 3],
    /// Environment reference linking this property to its applicability condition.
    pub environment_ref: Option<String>,
    /// Material conditions carrying temperature point or applicability range.
    pub conditions: Option<MaterialConditions>,
}

impl ThermalExpansionInput {
    /// Build from a [`MaterialValue::ThermalExpansion`] property, preserving
    /// its conditions and optional environment reference.
    #[must_use]
    pub fn from_material_value(
        value: &MaterialValue,
        basis: [[f64; 3]; 3],
        environment_ref: Option<String>,
        conditions: Option<MaterialConditions>,
    ) -> Option<Self> {
        let MaterialValue::ThermalExpansion { expansion, .. } = value else {
            return None;
        };
        Some(Self {
            principal: expansion.map(|e| Some(e.get())),
            basis,
            environment_ref,
            conditions,
        })
    }
}

/// Outcome of evaluating a directional thermal expansion tensor at a query
/// temperature in a placed occurrence's parent frame.
#[derive(Debug, Clone, PartialEq)]
pub enum ThermalExpansionOutcome {
    /// Full 3x3 symmetric tensor and its diagonal entries `[xx, yy, zz]` in parent axes (`K^-1`).
    Evaluated {
        /// Symmetric tensor in parent axes (`K^-1`).
        tensor: SymmetricTensor3,
        /// Diagonal entries `[xx, yy, zz]` in parent axes (`K^-1`).
        diagonal: [f64; 3],
    },
    /// Environment reference or temperature applicability condition is missing or reversed.
    UnresolvedCondition {
        /// Explanation of the missing condition.
        reason: &'static str,
    },
    /// Query temperature falls outside the declared applicability interval.
    OutsideApplicabilityInterval {
        /// Queried temperature in kelvins.
        query_k: f64,
        /// Lower bound in kelvins, if stated.
        low_k: Option<f64>,
        /// Upper bound in kelvins, if stated.
        high_k: Option<f64>,
    },
    /// One or more principal components are absent; absent values never become zero.
    IncompleteTensor {
        /// Missing principal axis indices (`0`, `1`, or `2`).
        missing_axes: Vec<usize>,
    },
}

/// Evaluate a directional thermal expansion tensor expressed in parent axes
/// after applying `occurrence_rotation` (`R_occ * R_basis * diag(a) * R_basis^T * R_occ^T`).
#[must_use]
pub fn evaluate_thermal_expansion(
    input: &ThermalExpansionInput,
    occurrence_rotation: [[f64; 3]; 3],
    query_k: Option<f64>,
) -> ThermalExpansionOutcome {
    let missing_axes: Vec<usize> = input
        .principal
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.is_none().then_some(i))
        .collect();
    if !missing_axes.is_empty() {
        return ThermalExpansionOutcome::IncompleteTensor { missing_axes };
    }
    if input.environment_ref.is_none() {
        return ThermalExpansionOutcome::UnresolvedCondition {
            reason: "environment reference is missing",
        };
    }
    let Some(conditions) = &input.conditions else {
        return ThermalExpansionOutcome::UnresolvedCondition {
            reason: "temperature applicability condition is missing",
        };
    };
    let Some(query_k) = query_k else {
        return ThermalExpansionOutcome::UnresolvedCondition {
            reason: "query temperature is missing",
        };
    };
    match conditions.temperature_applicability(query_k) {
        TemperatureApplicability::InRange => {}
        TemperatureApplicability::OutOfRange => {
            return ThermalExpansionOutcome::OutsideApplicabilityInterval {
                query_k,
                low_k: conditions
                    .temperature_range
                    .and_then(|r| r[0])
                    .map(cadmpeg_ir::scalar::PositiveReal::get),
                high_k: conditions
                    .temperature_range
                    .and_then(|r| r[1])
                    .map(cadmpeg_ir::scalar::PositiveReal::get),
            };
        }
        TemperatureApplicability::Unresolved => {
            return ThermalExpansionOutcome::UnresolvedCondition {
                reason: "temperature applicability condition is unresolved or reversed",
            };
        }
    }
    let [Some(a0), Some(a1), Some(a2)] = input.principal else {
        return ThermalExpansionOutcome::IncompleteTensor {
            missing_axes: vec![0, 1, 2],
        };
    };
    let total_rot = mat_mul(occurrence_rotation, input.basis);
    let tensor = SymmetricTensor3::diagonal(a0, a1, a2).rotate(total_rot);
    let diagonal = tensor.diagonal_entries();
    ThermalExpansionOutcome::Evaluated { tensor, diagonal }
}

fn mat_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn transpose(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ]
}

#[cfg(test)]
mod tests;
