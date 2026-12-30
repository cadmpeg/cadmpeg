// SPDX-License-Identifier: Apache-2.0
//! Bounded Rhino document properties, settings, units, and layer metadata.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::decode::{utf16le_units, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::scalar::{
    FiniteReal, NonNegativeReal, PositiveAngle, PositiveLength, PositiveReal,
};
use serde::Serialize;

use crate::chunks::{
    checked_count_bytes, checksum_note, open_long_chunk, warn_checksum, ArchiveVersion,
    BoundedReader, FramingError,
};
use crate::class_wrapper::{
    parse_class_wrapper_with_userdata, userdata_records, ClassUserdata, UserdataSource,
};
use crate::records::{OpaqueRecord, Record, Table};
use crate::wire::{
    finite, read_finite, read_finite_array, read_uuid_list, uuid, DecoderBound, Uuid,
};

// resource-cap: MAX_STRING_BYTES = 2
const MAX_STRING_BYTES: usize = 1 << 20;
// resource-cap: MAX_ARRAY_ITEMS = 2
const MAX_ARRAY_ITEMS: usize = 1 << 16;
const PROPERTIES: u32 = 0x1000_0014;
const SETTINGS: u32 = 0x1000_0015;
const LAYER: u32 = 0x1000_0011;
const LAYER_RECORD: u32 = 0x2000_8050;
const REVISION_HISTORY: u32 = 0x2000_8021;
const NOTES: u32 = 0x2000_8022;
const PREVIEW: u32 = 0x2000_8023;
const COMPRESSED_PREVIEW: u32 = 0x2000_8025;
const APPLICATION: u32 = 0x2000_8024;
const WRITER_VERSION: u32 = 0xa000_0026;
const AS_FILE_NAME: u32 = 0x2000_8027;
const UNITS: u32 = 0x2000_8031;
const PLUGIN_LIST: u32 = 0x2000_8135;
const RENDER_MESH: u32 = 0x2000_8032;
const ANALYSIS_MESH: u32 = 0x2000_8033;
const CURRENT_LAYER: u32 = 0xa000_0038;
const CURRENT_MATERIAL: u32 = 0x2000_8039;
const CURRENT_COLOR: u32 = 0x2000_803a;
const CURRENT_WIRE_DENSITY: u32 = 0xa000_003c;
const MODEL_URL: u32 = 0x2000_8131;
const CURRENT_FONT: u32 = 0xa000_0132;
const CURRENT_DIMSTYLE: u32 = 0xa000_0133;
const ATTRIBUTES: u32 = 0x2000_8134;
const ON_LAYER_UUID: Uuid = Uuid::from_canonical([
    0x95, 0x80, 0x98, 0x13, 0xe9, 0x85, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const ANONYMOUS: u32 = 0x4000_8000;
const MODEL_ATTRIBUTES: u32 = 0x4000_8002;
pub(crate) const LAYER_EXTENSIONS: Uuid = Uuid::from_canonical([
    0x3e, 0x49, 0x04, 0xe6, 0xe9, 0x30, 0x4f, 0xbc, 0xaa, 0x42, 0xeb, 0xd4, 0x07, 0xae, 0xfe, 0x3b,
]);
const LAYER_PER_VIEWPORT_ID: u32 = 1;
const LAYER_PER_VIEWPORT_COLOR: u32 = 2;
const LAYER_PER_VIEWPORT_PLOT_COLOR: u32 = 4;
const LAYER_PER_VIEWPORT_PLOT_WEIGHT: u32 = 8;
const LAYER_PER_VIEWPORT_VISIBLE: u32 = 16;
const LAYER_PER_VIEWPORT_PERSISTENT_VISIBILITY: u32 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceRange {
    pub(crate) range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point3(pub(crate) FiniteVector<3>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vector3(pub(crate) FiniteVector<3>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Interval(pub(crate) FiniteVector<2>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CoordinateLane<const N: usize> {
    Admitted(FiniteVector<N>),
    /// Reconstruction arithmetic preserves its result, including overflow.
    Derived([f64; N]),
}

impl<const N: usize> CoordinateLane<N> {
    pub(crate) fn get(self) -> [f64; N] {
        match self {
            Self::Admitted(value) => value.get(),
            Self::Derived(value) => value,
        }
    }
}

impl<const N: usize> Serialize for CoordinateLane<N>
where
    [f64; N]: Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(serializer)
    }
}

impl CoordinateLane<4> {
    pub(crate) fn with_fourth(self, value: FiniteReal) -> Self {
        match self {
            Self::Admitted(values) => Self::Admitted(values.with_fourth(value)),
            Self::Derived(mut values) => {
                values[3] = value.get();
                Self::Derived(values)
            }
        }
    }
}

impl<const N: usize> std::ops::Deref for CoordinateLane<N> {
    type Target = [f64; N];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Admitted(value) => value.as_raw(),
            Self::Derived(value) => value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Plane {
    pub(crate) origin: CoordinateLane<3>,
    pub(crate) xaxis: FiniteVector<3>,
    pub(crate) yaxis: FiniteVector<3>,
    pub(crate) zaxis: FiniteVector<3>,
    pub(crate) equation: CoordinateLane<4>,
}

impl Plane {
    pub(crate) fn scaled(
        mut self,
        scale: MillimeterScale,
        offset: usize,
        origin_refusal: &str,
        equation_refusal: &str,
    ) -> Result<Self, FramingError> {
        let origin = self.origin.get();
        let mut scaled = [FiniteReal::ZERO; 3];
        for index in 0..3 {
            scaled[index] = scaled_coordinate(origin[index], scale).map_err(|unscaled| {
                unscaled.charge(FramingError::structural(offset, origin_refusal))
            })?;
        }
        self.origin = CoordinateLane::Admitted(scaled.into());
        let constant = scaled_coordinate(self.equation[3], scale).map_err(|unscaled| {
            unscaled.charge(FramingError::structural(offset, equation_refusal))
        })?;
        self.equation = self.equation.with_fourth(constant);
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BoundingBox {
    pub(crate) minimum: Point3,
    pub(crate) maximum: Point3,
}

/// A serialized row-major 4×4 transform with finite entries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Xform(pub(crate) FiniteVector<16>);

impl Xform {
    /// The transform of positions in millimetres that this transform of
    /// positions in file units is. `None` where an entry overflows.
    pub(crate) fn to_millimetres(self, scale: MillimeterScale) -> Option<Self> {
        let mut entries = self.0.get();
        for index in [3, 7, 11] {
            entries[index] *= scale.value();
        }
        for index in [12, 13, 14] {
            entries[index] /= scale.value();
        }
        FiniteVector::new(entries).map(Self)
    }
}

/// A UTF-16 UTC time tuple as written by Rhino.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UtcTime {
    pub(crate) fields: [i32; 8],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Properties {
    pub(crate) writer_version: Option<i64>,
    pub(crate) revision_history: Option<RevisionHistory>,
    pub(crate) notes: Option<Notes>,
    pub(crate) application: Option<Application>,
    pub(crate) as_file_name: Option<String>,
    pub(crate) previews: Vec<PreviewDescriptor>,
}

#[derive(Debug, Clone)]
pub(crate) struct RevisionHistory {
    pub(crate) source: SourceRange,
    pub(crate) created_by: String,
    pub(crate) created: UtcTime,
    pub(crate) last_edited_by: String,
    pub(crate) last_edited: UtcTime,
    pub(crate) revision_count: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct Notes {
    pub(crate) source: SourceRange,
    pub(crate) html: bool,
    pub(crate) text: String,
    pub(crate) visible: bool,
    pub(crate) rectangle: [i32; 4],
    pub(crate) locked: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Application {
    pub(crate) source: SourceRange,
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewDescriptor {
    pub(crate) source: SourceRange,
    pub(crate) compressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum StandardUnit {
    Microns = 1,
    Millimeters = 2,
    Centimeters = 3,
    Meters = 4,
    Kilometers = 5,
    Microinches = 6,
    Mils = 7,
    Inches = 8,
    Feet = 9,
    Miles = 10,
    Angstroms = 12,
    Nanometers = 13,
    Decimeters = 14,
    Dekameters = 15,
    Hectometers = 16,
    Megameters = 17,
    Gigameters = 18,
    Yards = 19,
    PrinterPoints = 20,
    PrinterPicas = 21,
    NauticalMiles = 22,
    AstronomicalUnits = 23,
    LightYears = 24,
    Parsecs = 25,
}

impl StandardUnit {
    pub(crate) const fn from_value(value: i32) -> Option<Self> {
        Some(match value {
            1 => Self::Microns,
            2 => Self::Millimeters,
            3 => Self::Centimeters,
            4 => Self::Meters,
            5 => Self::Kilometers,
            6 => Self::Microinches,
            7 => Self::Mils,
            8 => Self::Inches,
            9 => Self::Feet,
            10 => Self::Miles,
            12 => Self::Angstroms,
            13 => Self::Nanometers,
            14 => Self::Decimeters,
            15 => Self::Dekameters,
            16 => Self::Hectometers,
            17 => Self::Megameters,
            18 => Self::Gigameters,
            19 => Self::Yards,
            20 => Self::PrinterPoints,
            21 => Self::PrinterPicas,
            22 => Self::NauticalMiles,
            23 => Self::AstronomicalUnits,
            24 => Self::LightYears,
            25 => Self::Parsecs,
            _ => return None,
        })
    }

    pub(crate) fn value(self) -> i32 {
        i32::from(self.code_and_millimeters().0)
    }

    const fn code_and_millimeters(self) -> (u8, f64) {
        match self {
            Self::Microns => (1, UnitSymbol::Um.canonical().0),
            Self::Millimeters => (2, UnitSymbol::Mm.canonical().0),
            Self::Centimeters => (3, UnitSymbol::Cm.canonical().0),
            Self::Meters => (4, UnitSymbol::M.canonical().0),
            Self::Kilometers => (5, UnitSymbol::Km.canonical().0),
            Self::Microinches => (6, 0.000_025_4),
            Self::Mils => (7, 0.0254),
            Self::Inches => (8, UnitSymbol::In.canonical().0),
            Self::Feet => (9, UnitSymbol::Ft.canonical().0),
            Self::Miles => (10, UnitSymbol::Mi.canonical().0),
            Self::Angstroms => (12, 0.000_000_1),
            Self::Nanometers => (13, UnitSymbol::Nm.canonical().0),
            Self::Decimeters => (14, 100.0),
            Self::Dekameters => (15, 10_000.0),
            Self::Hectometers => (16, 100_000.0),
            Self::Megameters => (17, 1_000_000_000.0),
            Self::Gigameters => (18, 1_000_000_000_000.0),
            Self::Yards => (19, UnitSymbol::Yd.canonical().0),
            Self::PrinterPoints => (20, 0.352_777_777_777_777_8),
            Self::PrinterPicas => (21, 4.233_333_333_333_333),
            Self::NauticalMiles => (22, 1_852_000.0),
            Self::AstronomicalUnits => (23, 149_597_870_000_000.0),
            Self::LightYears => (24, 9.460_730_472_580_8e18),
            Self::Parsecs => (25, 3.085_677_58e19),
        }
    }

    const fn millimeters_per_unit(self) -> f64 {
        self.code_and_millimeters().1
    }
}

const LAST_STANDARD_UNIT_VALUE: i32 = 25;

const STANDARD_MILLIMETER_SCALES: [PositiveReal; 26] = {
    let mut table = [PositiveReal::ONE; 26];
    let mut index = 0_usize;
    let mut value = 0_i32;
    while value <= LAST_STANDARD_UNIT_VALUE {
        if let Some(unit) = StandardUnit::from_value(value) {
            table[index] = match PositiveReal::new(unit.millimeters_per_unit()) {
                Some(scale) => scale,
                None => panic!("a standard unit scale must be finite and positive"),
            };
        }
        if let (Some(next_index), Some(next_value)) = (index.checked_add(1), value.checked_add(1)) {
            index = next_index;
            value = next_value;
        } else {
            break;
        }
    }
    table
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CustomUnit {
    meters_per_unit: PositiveReal,
    millimeters_per_unit: MillimeterScale,
    name: String,
}

impl CustomUnit {
    pub(crate) fn meters_per_unit(&self) -> PositiveReal {
        self.meters_per_unit
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UnitSystem {
    None,
    Standard(StandardUnit),
    Custom(CustomUnit),
    Unset,
}

impl UnitSystem {
    pub(crate) fn custom(meters_per_unit: f64, name: String) -> Option<Self> {
        let millimeters_per_unit = MillimeterScale::new(meters_per_unit * 1000.0)?;
        Some(Self::Custom(CustomUnit {
            meters_per_unit: PositiveReal::new(meters_per_unit)?,
            millimeters_per_unit,
            name,
        }))
    }

    pub(crate) fn cadir_units(&self) -> Option<cadmpeg_ir::design::units::UnitSystem> {
        use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem as CadUnitSystem};
        let length = match self {
            Self::Standard(unit) => match unit {
                StandardUnit::Nanometers => UnitSymbol::Nm,
                StandardUnit::Microns => UnitSymbol::Um,
                StandardUnit::Millimeters => UnitSymbol::Mm,
                StandardUnit::Centimeters => UnitSymbol::Cm,
                StandardUnit::Meters => UnitSymbol::M,
                StandardUnit::Kilometers => UnitSymbol::Km,
                StandardUnit::Inches => UnitSymbol::In,
                StandardUnit::Feet => UnitSymbol::Ft,
                StandardUnit::Yards => UnitSymbol::Yd,
                StandardUnit::Miles => UnitSymbol::Mi,
                _ => return None,
            },
            _ => return None,
        };
        Some(CadUnitSystem {
            length,
            angle: None,
            mass: None,
            time: None,
        })
    }

    pub(crate) fn value(&self) -> i32 {
        match self {
            Self::None => 0,
            Self::Standard(unit) => unit.value(),
            Self::Custom(_) => 11,
            Self::Unset => 255,
        }
    }

    fn millimeters_per_unit(&self) -> Option<f64> {
        match self {
            Self::Unset => None,
            Self::None => Some(MillimeterScale::IDENTITY.value()),
            Self::Standard(unit) => Some(unit.millimeters_per_unit()),
            Self::Custom(unit) => Some(unit.millimeters_per_unit.value()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DistanceDisplay {
    pub(crate) mode: i32,
    pub(crate) precision: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnitsAndTolerances {
    pub(crate) unit: UnitSystem,
    pub(crate) absolute_tolerance: Option<PositiveReal>,
    pub(crate) absolute_tolerance_millimeters: Option<PositiveLength>,
    pub(crate) angular_tolerance: Option<PositiveAngle>,
    pub(crate) relative_tolerance: Option<PositiveReal>,
    pub(crate) distance_display: Option<DistanceDisplay>,
}

impl UnitsAndTolerances {
    pub(crate) fn millimeters_per_unit(&self) -> Option<f64> {
        self.unit.millimeters_per_unit()
    }

    pub(crate) fn absolute_tolerance_millimeters(&self) -> Option<PositiveLength> {
        self.absolute_tolerance_millimeters
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MillimeterScale(PositiveReal);

impl From<StandardUnit> for MillimeterScale {
    fn from(unit: StandardUnit) -> Self {
        Self(STANDARD_MILLIMETER_SCALES[usize::from(unit.code_and_millimeters().0)])
    }
}

impl MillimeterScale {
    pub(crate) const IDENTITY: Self = Self(PositiveReal::ONE);

    fn new(millimeters_per_unit: f64) -> Option<Self> {
        PositiveReal::new(millimeters_per_unit).map(Self)
    }

    pub(crate) fn value(self) -> f64 {
        self.0.get()
    }

    pub(crate) const fn positive(self) -> PositiveReal {
        self.0
    }

    pub(crate) fn real(self) -> FiniteReal {
        self.0.into()
    }
}

/// The coordinate-unit fact carried by a scanned document.
///
/// The format scales unit system `None` to every other unit by 1, so its
/// coordinates bind as millimetres and the decode charges that assumption.
/// `Unset` and a missing units record provide no coordinate scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum UnitBinding {
    Millimeters(MillimeterScale),
    Unavailable,
}

impl UnitBinding {
    pub(crate) fn from_units(units: Option<&UnitsAndTolerances>) -> Self {
        units.map_or(Self::Unavailable, |units| Self::from_unit(&units.unit))
    }

    fn from_unit(unit: &UnitSystem) -> Self {
        match unit {
            UnitSystem::None => Self::Millimeters(MillimeterScale::IDENTITY),
            UnitSystem::Unset => Self::Unavailable,
            UnitSystem::Standard(unit) => Self::Millimeters((*unit).into()),
            UnitSystem::Custom(unit) => Self::Millimeters(unit.millimeters_per_unit),
        }
    }

    pub(crate) fn neutral_scale(self) -> Option<MillimeterScale> {
        match self {
            Self::Millimeters(scale) => Some(scale),
            Self::Unavailable => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Millimeters(_) => "millimeters",
            Self::Unavailable => "unavailable",
        }
    }
}

/// `SubD` display fields nested in mesh parameters version 1.5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SubDDisplayParameters {
    /// Anonymous chunk minor version.
    pub(crate) version: i32,
    /// Adaptive display density.
    pub(crate) display_density: u32,
    /// Component location enum.
    pub(crate) mesh_location: u32,
    /// Whether the display density is absolute, introduced at version 2.
    display_density_is_absolute: Option<bool>,
    /// Whether curvature is computed, introduced at version 3.
    compute_curvature: Option<bool>,
}

/// Serialized mesh parameters used by settings records.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MeshParameters {
    /// Packed version.
    pub(crate) version: (u8, u8),
    /// Mesh generation switches.
    #[serde(flatten)]
    pub(crate) generation: MeshGenerationFlags,
    /// Mesh refinement switches.
    #[serde(flatten)]
    refinement: MeshRefinementFlags,
    /// Obsolete weld field retained in the wire layout.
    pub(crate) obsolete_weld: i32,
    /// Meshing tolerance.
    pub(crate) tolerance: FiniteReal,
    /// Minimum edge length.
    min_edge_length: FiniteReal,
    /// Maximum edge length.
    max_edge_length: FiniteReal,
    /// Grid aspect ratio.
    grid_aspect_ratio: FiniteReal,
    /// Minimum grid count.
    grid_min_count: i32,
    /// Maximum grid count.
    grid_max_count: i32,
    /// Grid angle in radians.
    grid_angle_radians: FiniteReal,
    /// Grid amplification factor.
    grid_amplification: FiniteReal,
    /// Refinement angle in radians.
    refine_angle_radians: FiniteReal,
    /// Obsolete combine angle retained in the wire layout.
    obsolete_combine_angle: FiniteReal,
    /// Face-type enum: 0 mixed, 1 triangles, 2 quads.
    face_type: i32,
    /// Texture-range mode, introduced at minor 1.
    texture_range: Option<u32>,
    /// Custom-settings flag, introduced at minor 2.
    pub(crate) custom_settings: Option<bool>,
    /// Relative tolerance, introduced at minor 2.
    relative_tolerance: Option<FiniteReal>,
    /// Mesher selector, introduced at minor 3.
    mesher: Option<u8>,
    /// Custom-settings-enabled flag, introduced at minor 4.
    pub(crate) custom_settings_enabled: Option<bool>,
    /// `SubD` display parameters, introduced at minor 5.
    pub(crate) subd: Option<SubDDisplayParameters>,
}

/// Flags that select the mesh generation method.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MeshGenerationFlags {
    /// Whether curvature is computed.
    pub(crate) compute_curvature: bool,
    /// Whether simple planes are used.
    pub(crate) simple_planes: bool,
}

/// Flags that select mesh refinement behavior.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct MeshRefinementFlags {
    refine: bool,
    jagged_seams: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettingDescriptor {
    pub(crate) typecode: u32,
    pub(crate) source: SourceRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SettingSelection<T> {
    pub(crate) value: T,
    pub(crate) source: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EarthAnchor {
    pub(crate) version: (i32, i32),
    pub(crate) latitude: f64,
    pub(crate) longitude: f64,
    pub(crate) elevation: f64,
    pub(crate) model_point: [f64; 3],
    pub(crate) model_north: [f64; 3],
    pub(crate) model_east: [f64; 3],
    pub(crate) legacy_elevation_reference: Option<i32>,
    pub(crate) anchor_uuid: Option<Uuid>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) url_tag: Option<String>,
    pub(crate) earth_coordinate_system: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct IoSettings {
    pub(crate) version: (i32, i32),
    pub(crate) save_texture_bitmaps: bool,
    pub(crate) linked_idef_update_policy: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SettingsCurrentUuids {
    pub(crate) layer: Option<Uuid>,
    pub(crate) render_material: Option<Uuid>,
    pub(crate) line_pattern: Option<Uuid>,
    pub(crate) text_style: Option<Uuid>,
    pub(crate) dimension_style: Option<Uuid>,
    pub(crate) hatch_pattern: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SettingsAttributes {
    pub(crate) source: SourceRange,
    pub(crate) version: (u8, u8),
    pub(crate) linetype_display_scale: FiniteReal,
    pub(crate) current_plot_color: [u8; 4],
    pub(crate) current_plot_color_source: i32,
    pub(crate) current_linetype_index: i32,
    pub(crate) current_linetype_source: i32,
    pub(crate) page_units: Option<UnitsAndTolerances>,
    pub(crate) active_view_uuid: Option<Uuid>,
    pub(crate) model_basepoint: Option<[f64; 3]>,
    pub(crate) earth_anchor: Option<EarthAnchor>,
    pub(crate) save_texture_bitmaps: Option<bool>,
    pub(crate) io_settings: Option<IoSettings>,
    pub(crate) custom_render_mesh: Option<MeshParameters>,
    pub(crate) current_uuids: Option<SettingsCurrentUuids>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PluginDeveloper {
    pub(crate) organization: String,
    pub(crate) address: String,
    pub(crate) country: String,
    pub(crate) phone: String,
    pub(crate) email: String,
    pub(crate) website: String,
    pub(crate) update_url: String,
    pub(crate) fax: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct PluginSdk {
    pub(crate) platform: i32,
    pub(crate) version: i32,
    pub(crate) service_release: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginReference {
    pub(crate) source: SourceRange,
    pub(crate) version: (i32, i32),
    pub(crate) uuid: Uuid,
    pub(crate) plugin_type: i32,
    pub(crate) name: String,
    pub(crate) plugin_version: String,
    pub(crate) filename: String,
    pub(crate) developer: Option<PluginDeveloper>,
    pub(crate) sdk: Option<PluginSdk>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DocumentSettings {
    pub(crate) current_layer: Option<i64>,
    pub(crate) current_material: Option<SettingSelection<i32>>,
    pub(crate) current_color: Option<SettingSelection<[u8; 4]>>,
    pub(crate) current_wire_density: Option<i64>,
    pub(crate) current_font: Option<i64>,
    pub(crate) current_dimstyle: Option<i64>,
    pub(crate) model_url: Option<String>,
    pub(crate) units: Option<UnitsAndTolerances>,
    pub(crate) page_units: Option<UnitSystem>,
    pub(crate) model_basepoint: Option<[f64; 3]>,
    pub(crate) earth_anchor: Option<EarthAnchor>,
    pub(crate) render_mesh: Option<(SourceRange, MeshParameters)>,
    pub(crate) analysis_mesh: Option<(SourceRange, MeshParameters)>,
    pub(crate) attributes: Option<SettingsAttributes>,
    pub(crate) plugins: Vec<PluginReference>,
    pub(crate) unsupported: Vec<SettingDescriptor>,
}

impl DocumentSettings {
    pub(crate) fn page_scale(&self) -> Option<MillimeterScale> {
        match &self.page_units {
            Some(unit) => UnitBinding::from_unit(unit),
            None => UnitBinding::from_units(self.units.as_ref()),
        }
        .neutral_scale()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LayerHierarchy {
    pub(crate) parent_id: Uuid,
    pub(crate) expanded: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LayerPlot {
    pub(crate) color: [u8; 4],
    pub(crate) weight_mm: FiniteReal,
}

#[derive(Debug, Clone)]
pub(crate) struct LayerRecord {
    pub(crate) source: SourceRange,
    pub(crate) index: i32,
    pub(crate) iges_level: Option<i32>,
    pub(crate) render_material_index: i32,
    pub(crate) color: [u8; 4],
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) visible: bool,
    pub(crate) locked: bool,
    pub(crate) id: Option<Uuid>,
    pub(crate) hierarchy: Option<LayerHierarchy>,
    pub(crate) linetype_index: Option<i32>,
    pub(crate) plot: Option<LayerPlot>,
    pub(crate) display_material_id: Option<Uuid>,
    pub(crate) no_clipping_planes: Option<bool>,
    pub(crate) visible_in_new_details: Option<bool>,
    pub(crate) rendering: Option<RenderingAttributes>,
    pub(crate) extension_items: Vec<u8>,
    pub(crate) embedded_linetype: Option<EmbeddedDescriptor>,
    pub(crate) embedded_section_style: Option<EmbeddedDescriptor>,
    pub(crate) per_viewport_settings: Vec<LayerPerViewportSettings>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayerPerViewportSettings {
    pub(crate) viewport_id: Uuid,
    pub(crate) color: Option<[u8; 4]>,
    pub(crate) plot_color: Option<[u8; 4]>,
    pub(crate) plot_weight_mm: Option<LayerPlotWeight>,
    pub(crate) visible: Option<LayerVisibility>,
    pub(crate) persistent_visibility: Option<LayerVisibility>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LayerPlotWeight {
    Unset,
    Millimeters(NonNegativeReal),
}

impl LayerPlotWeight {
    fn new(value: f64) -> Option<Self> {
        let value = FiniteReal::new(value)?;
        if value.get() == -1.0 {
            Some(Self::Unset)
        } else {
            NonNegativeReal::from_finite(value).map(Self::Millimeters)
        }
    }

    fn get(self) -> f64 {
        match self {
            Self::Unset => -1.0,
            Self::Millimeters(value) => value.get(),
        }
    }
}

impl Serialize for LayerPlotWeight {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.get())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LayerVisibility {
    Visible,
    Hidden,
}

impl LayerVisibility {
    fn from_byte(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Visible),
            2 => Some(Self::Hidden),
            _ => None,
        }
    }

    pub(crate) fn as_u8(self) -> u8 {
        match self {
            Self::Visible => 1,
            Self::Hidden => 2,
        }
    }
}

impl LayerPerViewportSettings {
    pub(crate) fn settings_mask(&self) -> u32 {
        let mut mask = LAYER_PER_VIEWPORT_ID;
        if self.color.is_some() {
            mask |= LAYER_PER_VIEWPORT_COLOR;
        }
        if self.plot_color.is_some() {
            mask |= LAYER_PER_VIEWPORT_PLOT_COLOR;
        }
        if self.plot_weight_mm.is_some() {
            mask |= LAYER_PER_VIEWPORT_PLOT_WEIGHT;
        }
        if self.visible.is_some() {
            mask |= LAYER_PER_VIEWPORT_VISIBLE;
        }
        if self.persistent_visibility.is_some() {
            mask |= LAYER_PER_VIEWPORT_PERSISTENT_VISIBILITY;
        }
        mask
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmbeddedDescriptor {
    source: SourceRange,
    version: (i32, i32),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DocumentMetadata {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) properties: Properties,
    pub(crate) settings: DocumentSettings,
    pub(crate) layers: Vec<LayerRecord>,
    pub(crate) opaque_records: Vec<OpaqueRecord>,
}

fn finite_array<const N: usize>(
    offset: usize,
    values: [f64; N],
    label: &str,
) -> Result<FiniteVector<N>, FramingError> {
    FiniteVector::new(values).ok_or_else(|| {
        FramingError::structural(offset, format!("{label} contains a nonfinite value"))
    })
}

pub(crate) fn point(reader: &mut BoundedReader<'_>) -> Result<Point3, FramingError> {
    Ok(Point3(FiniteVector::from(read_finite_array::<
        3,
        FiniteReal,
    >(reader, "point")?)))
}

pub(crate) fn vector(reader: &mut BoundedReader<'_>) -> Result<Vector3, FramingError> {
    Ok(Vector3(FiniteVector::from(read_finite_array::<
        3,
        FiniteReal,
    >(reader, "vector")?)))
}

pub(crate) fn interval(reader: &mut BoundedReader<'_>) -> Result<Interval, FramingError> {
    let offset = reader.position();
    let values = [reader.f64()?, reader.f64()?];
    Ok(Interval(finite_array(offset, values, "interval")?))
}

pub(crate) fn plane(reader: &mut BoundedReader<'_>) -> Result<Plane, FramingError> {
    let origin = point(reader)?;
    let xaxis = vector(reader)?;
    let yaxis = vector(reader)?;
    let zaxis = vector(reader)?;
    let equation_offset = reader.position();
    let equation = [reader.f64()?, reader.f64()?, reader.f64()?, reader.f64()?];
    Ok(Plane {
        origin: CoordinateLane::Admitted(origin.0),
        xaxis: xaxis.0,
        yaxis: yaxis.0,
        zaxis: zaxis.0,
        equation: CoordinateLane::Admitted(finite_array(
            equation_offset,
            equation,
            "plane equation",
        )?),
    })
}

pub(crate) fn bbox(reader: &mut BoundedReader<'_>) -> Result<BoundingBox, FramingError> {
    Ok(BoundingBox {
        minimum: point(reader)?,
        maximum: point(reader)?,
    })
}

/// Reads a finite row-major transform.
pub(crate) fn xform(reader: &mut BoundedReader<'_>) -> Result<Xform, FramingError> {
    let offset = reader.position();
    let mut values = [0.0; 16];
    for value in &mut values {
        *value = reader.f64()?;
    }
    Ok(Xform(finite_array(offset, values, "transform")?))
}

pub(crate) fn utf16_payload<'a>(reader: &mut BoundedReader<'a>) -> Result<&'a [u8], FramingError> {
    let count_offset = reader.position();
    let count = usize::try_from(reader.u32()?)
        .map_err(|_| FramingError::structural(reader.position(), "UTF-16 count overflow"))?;
    let Some(byte_len) = count.checked_mul(2) else {
        return Err(FramingError::structural(
            reader.position(),
            format!("UTF-16 count {count} exceeds bounded string limit"),
        ));
    };
    if count > MAX_STRING_BYTES / 2 || byte_len > reader.remaining() {
        return Err(FramingError::structural(
            reader.position(),
            format!("UTF-16 count {count} exceeds bounded string limit"),
        ));
    }
    if count == 0 {
        return Ok(&[]);
    }
    let bytes = reader.take(byte_len)?;
    let terminator_offset = byte_len.checked_sub(2).ok_or(FramingError::Overflow {
        offset: count_offset,
    })?;
    if View::u16_le_at(bytes, terminator_offset) != Some(0) {
        return Err(FramingError::structural(
            count_offset,
            "UTF-16 string is missing NUL terminator",
        ));
    }
    bytes
        .get(..terminator_offset)
        .ok_or(FramingError::Overflow {
            offset: count_offset,
        })
}

/// Decodes a length-prefixed UTF-16 string.
pub(crate) fn utf16_retained(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    operation: &'static str,
) -> Result<String, FramingError> {
    let bytes = utf16_payload(reader)?;
    decode_utf16_retained(ctx, bytes, reader.position(), operation)
}

fn decode_utf16_retained(
    _ctx: &DecodeContext<'_>,
    bytes: &[u8],
    error_offset: usize,
    _operation: &'static str,
) -> Result<String, FramingError> {
    cadmpeg_core::decode::utf16le_text(bytes, bytes.len() / 2, false).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => FramingError::Resource(limit),
        _ => FramingError::structural(error_offset, "invalid UTF-16 surrogate sequence"),
    })
}

/// A validated UTF-16 window whose retained copy can be deferred.
pub(crate) struct DeferredUtf16<'a> {
    bytes: &'a [u8],
    error_offset: usize,
}

pub(crate) fn utf16_deferred<'a>(
    reader: &mut BoundedReader<'a>,
) -> Result<DeferredUtf16<'a>, FramingError> {
    let bytes = utf16_payload(reader)?;
    let error_offset = reader.position();

    for character in char::decode_utf16(utf16le_units(bytes)) {
        character.map_err(|_| {
            FramingError::structural(error_offset, "invalid UTF-16 surrogate sequence")
        })?;
    }
    Ok(DeferredUtf16 {
        bytes,
        error_offset,
    })
}

impl DeferredUtf16<'_> {
    pub(crate) fn admit(
        self,
        ctx: &DecodeContext<'_>,
        operation: &'static str,
    ) -> Result<String, FramingError> {
        decode_utf16_retained(ctx, self.bytes, self.error_offset, operation)
    }
}

fn color(reader: &mut BoundedReader<'_>) -> Result<[u8; 4], FramingError> {
    reader.array()
}

fn parse_layer_extensions(
    data: &[u8],
    descriptor: &ClassUserdata,
    archive: ArchiveVersion,
    parent_id: Option<Uuid>,
    warnings: &mut Diagnostics,
) -> Result<Vec<LayerPerViewportSettings>, FramingError> {
    let (outer, mut outer_reader) = open_long_chunk(
        data,
        descriptor.payload_range.start,
        descriptor.payload_range.end,
        archive,
        ANONYMOUS,
        "layer extensions payload is not a long anonymous chunk",
    )?;
    let major = outer_reader.i32()?;
    let minor = outer_reader.i32()?;
    if major != 1 || minor < 0 {
        return Err(FramingError::unsupported(
            outer.body().start,
            "layer extensions version is unsupported",
        ));
    }
    let count = outer_reader.checked_count(1, MAX_ARRAY_ITEMS)?;
    let parent_is_nil = parent_id.is_none_or(Uuid::is_nil);

    let mut values = Vec::new();
    let mut entry_ranges = Vec::new();

    for _ in 0..count {
        let entry = crate::chunks::anonymous_chunk(
            &outer_reader,
            archive,
            "layer extensions entry is not a long anonymous chunk",
        )?;
        warn_checksum(data, &entry, &[], "layer extensions entry", warnings)?;
        entry_ranges.push(entry.range());
        let mut entry_reader = BoundedReader::new(data, entry.body().start, entry.body().end)?;
        let entry_major = entry_reader.i32()?;
        let entry_minor = entry_reader.i32()?;
        if entry_major != 1 || entry_minor < 0 {
            return Err(FramingError::unsupported(
                entry.body().start,
                "layer extensions entry version is unsupported",
            ));
        }
        let bits = entry_reader.u32()?;
        let viewport_id = if bits & LAYER_PER_VIEWPORT_ID != 0 {
            uuid(&mut entry_reader)?
        } else {
            Uuid::nil()
        };
        let color_value = if bits & LAYER_PER_VIEWPORT_COLOR != 0 {
            Some(color(&mut entry_reader)?)
        } else {
            None
        };
        let plot_color_value = if bits & LAYER_PER_VIEWPORT_PLOT_COLOR != 0 {
            Some(color(&mut entry_reader)?)
        } else {
            None
        };
        let plot_weight_mm = if bits & LAYER_PER_VIEWPORT_PLOT_WEIGHT != 0 {
            let offset = entry_reader.position();
            let value = entry_reader.f64()?;
            Some(LayerPlotWeight::new(value).ok_or_else(|| {
                FramingError::structural(offset, "invalid layer per-viewport plot weight")
            })?)
        } else {
            None
        };
        let (visible_value, compatibility_visible) = if bits & LAYER_PER_VIEWPORT_VISIBLE != 0 {
            let offset = entry_reader.position();
            let value = LayerVisibility::from_byte(entry_reader.u8()?).ok_or_else(|| {
                FramingError::structural(offset, "invalid layer per-viewport visibility")
            })?;
            let compatibility_value = if entry_minor >= 1 {
                let offset = entry_reader.position();
                Some(
                    LayerVisibility::from_byte(entry_reader.u8()?).ok_or_else(|| {
                        FramingError::structural(
                            offset,
                            "invalid layer per-viewport persistent visibility",
                        )
                    })?,
                )
            } else {
                None
            };
            (Some(value), compatibility_value)
        } else {
            (None, None)
        };
        let persistent_value =
            if entry_minor >= 2 && bits & LAYER_PER_VIEWPORT_PERSISTENT_VISIBILITY != 0 {
                let offset = entry_reader.position();
                Some(
                    LayerVisibility::from_byte(entry_reader.u8()?).ok_or_else(|| {
                        FramingError::structural(
                            offset,
                            "invalid layer per-viewport persistent visibility",
                        )
                    })?,
                )
            } else {
                compatibility_visible
            };
        entry_reader.skip_remaining()?;

        let color = color_value.filter(|value| *value != [u8::MAX; 4]);
        let plot_color = plot_color_value.filter(|value| *value != [u8::MAX; 4]);
        let visible = visible_value;
        let persistent_visibility = if parent_is_nil {
            None
        } else {
            persistent_value
        };
        if !viewport_id.is_nil()
            && (color.is_some()
                || plot_color.is_some()
                || plot_weight_mm.is_some()
                || visible.is_some()
                || persistent_visibility.is_some())
        {
            values.push(LayerPerViewportSettings {
                viewport_id,
                color,
                plot_color,
                plot_weight_mm,
                visible,
                persistent_visibility,
            });
        }
        outer_reader.advance_past(&entry)?;
    }
    outer_reader.skip_remaining()?;
    warn_checksum(data, &outer, &entry_ranges, "layer extensions", warnings)?;
    values.sort_by(|a, b| {
        a.viewport_id
            .cmp(&b.viewport_id)
            .then_with(|| a.settings_mask().cmp(&b.settings_mask()))
            .then_with(|| a.visible.cmp(&b.visible))
            .then_with(|| a.persistent_visibility.cmp(&b.persistent_visibility))
            .then_with(|| {
                a.color
                    // endian-exception: packed-color-order
                    .map(u32::from_le_bytes)
                    // endian-exception: packed-color-order
                    .cmp(&b.color.map(u32::from_le_bytes))
            })
            .then_with(|| {
                a.plot_color
                    // endian-exception: packed-color-order
                    .map(u32::from_le_bytes)
                    // endian-exception: packed-color-order
                    .cmp(&b.plot_color.map(u32::from_le_bytes))
            })
            .then_with(|| match (a.plot_weight_mm, b.plot_weight_mm) {
                (Some(a), Some(b)) => a.get().total_cmp(&b.get()),
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
            })
    });
    Ok(values)
}

fn packed(reader: &mut BoundedReader<'_>) -> Result<(u8, u8), FramingError> {
    let value = reader.u8()?;
    Ok((value >> 4, value & 0x0f))
}

fn times(reader: &mut BoundedReader<'_>) -> Result<UtcTime, FramingError> {
    let mut fields = [0; 8];
    for field in &mut fields {
        *field = reader.i32()?;
    }
    Ok(UtcTime { fields })
}

fn short_index(record: &Record, label: &str) -> Result<i64, FramingError> {
    record
        .short_value()
        .filter(|value| (-1..=i64::from(i32::MAX)).contains(value))
        .ok_or_else(|| FramingError::Structural {
            offset: record.range.start,
            message: format!("{label} is not a valid short index"),
        })
}

fn parse_revision(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
) -> Result<RevisionHistory, FramingError> {
    read_record_body(data, record, |reader| {
        let version = packed(reader)?;
        if version.0 != 1 {
            return Err(FramingError::unsupported(
                reader.position(),
                "unsupported revision-history version",
            ));
        }
        Ok(RevisionHistory {
            source: SourceRange {
                range: record.range.clone(),
            },
            created_by: utf16_retained(ctx, reader, "Rhino revision creator")?,
            created: times(reader)?,
            last_edited_by: utf16_retained(ctx, reader, "Rhino revision editor")?,
            last_edited: times(reader)?,
            revision_count: reader.i32()?,
        })
    })
}

fn parse_notes(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
) -> Result<Notes, FramingError> {
    read_record_body(data, record, |reader| {
        let version = packed(reader)?;
        if version.0 != 1 {
            return Err(FramingError::unsupported(
                reader.position(),
                "unsupported notes version",
            ));
        }
        let html = reader.i32()? != 0;
        let text = utf16_retained(ctx, reader, "Rhino document notes")?;
        let visible = reader.i32()? != 0;
        let rectangle = [reader.i32()?, reader.i32()?, reader.i32()?, reader.i32()?];
        let locked = version.1 >= 1 && reader.bool()?;
        Ok(Notes {
            source: SourceRange {
                range: record.range.clone(),
            },
            html,
            text,
            visible,
            rectangle,
            locked,
        })
    })
}

fn parse_application(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
) -> Result<Application, FramingError> {
    read_record_body(data, record, |reader| {
        packed(reader)?;
        Ok(Application {
            source: SourceRange {
                range: record.range.clone(),
            },
            name: utf16_retained(ctx, reader, "Rhino application name")?,
            url: utf16_retained(ctx, reader, "Rhino application URL")?,
            details: utf16_retained(ctx, reader, "Rhino application details")?,
        })
    })
}

pub(crate) fn standard_scale(value: i32) -> Option<f64> {
    StandardUnit::from_value(value).map(StandardUnit::millimeters_per_unit)
}

fn read_record_body_checked<'a, T>(
    data: &'a [u8],
    record: &Record,
    parse: impl FnOnce(&mut BoundedReader<'a>) -> Result<T, FramingError>,
) -> Result<(T, bool), FramingError> {
    let mut reader = BoundedReader::new(data, record.body().start, record.body().end)?;
    let value = parse(&mut reader)?;
    let has_trailing = reader.remaining() > 0;
    reader.skip_remaining()?;
    Ok((value, has_trailing))
}

fn read_record_body<'a, T>(
    data: &'a [u8],
    record: &Record,
    parse: impl FnOnce(&mut BoundedReader<'a>) -> Result<T, FramingError>,
) -> Result<T, FramingError> {
    read_record_body_checked(data, record, parse).map(|(value, _)| value)
}

fn parse_units(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    warnings: &mut Diagnostics,
) -> Result<UnitsAndTolerances, FramingError> {
    read_record_body(data, record, |reader| {
        parse_units_reader(ctx, reader, true, Some(warnings))
    })
}

fn parse_units_reader(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    retain_custom_name: bool,
    warnings: Option<&mut Diagnostics>,
) -> Result<UnitsAndTolerances, FramingError> {
    parse_units_reader_checked(ctx, reader, retain_custom_name, warnings).map(|(units, _)| units)
}

fn parse_units_reader_checked(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    retain_custom_name: bool,
    mut warnings: Option<&mut Diagnostics>,
) -> Result<(UnitsAndTolerances, bool), FramingError> {
    let version = reader.i32()?;
    let legacy = version == 1;
    if !legacy && !(100..200).contains(&version) {
        return Err(FramingError::unsupported(
            reader.position(),
            "unsupported units structure version",
        ));
    }
    let unit_value = reader.i32()?;
    let absolute = read_finite(reader, "absolute tolerance")?;
    let (relative, relative_offset, angular, angular_offset) = if legacy {
        let relative_offset = reader.position();
        let relative = reader.f64()?;
        let angular_offset = reader.position();
        let angular = reader.f64()?;
        (relative, relative_offset, angular, angular_offset)
    } else {
        let angular_offset = reader.position();
        let angular = reader.f64()?;
        let relative_offset = reader.position();
        let relative = reader.f64()?;
        (relative, relative_offset, angular, angular_offset)
    };
    let angular_raw = finite(angular_offset, angular, "angular tolerance")?;
    let relative_raw = finite(relative_offset, relative, "relative tolerance")?;
    let mut check_tol = |ok: bool, msg: &str| {
        if !ok {
            if let Some(warnings) = warnings.as_deref_mut() {
                warnings.push_coded(
                    crate::loss::RhinoLossCode::RedundantFieldRepaired,
                    format_args!("{msg}; unit preserved without it"),
                );
            }
        }
    };
    let absolute = PositiveReal::from_finite(absolute);
    check_tol(absolute.is_some(), "absolute tolerance must be positive");
    let angular = PositiveAngle::from_assigned_real(angular_raw)
        .filter(|angular| angular.get() <= std::f64::consts::PI);
    check_tol(angular.is_some(), "angular tolerance must be in (0, pi]");
    let relative = PositiveReal::from_finite(relative_raw).filter(|relative| relative.get() < 1.0);
    check_tol(relative.is_some(), "relative tolerance must be in (0, 1)");
    let distance_display = if !legacy && version >= 101 {
        Some(DistanceDisplay {
            mode: reader.i32()?,
            precision: reader.i32()?,
        })
    } else {
        None
    };
    let custom = if !legacy && version >= 102 {
        let scale = reader.f64()?;
        let name = utf16_deferred(reader)?;
        Some((scale, name))
    } else {
        None
    };
    let unit = match unit_value {
        0 => UnitSystem::None,
        11 => {
            let (scale, name) = custom.ok_or_else(|| {
                FramingError::structural(reader.position(), "custom unit has no scale")
            })?;
            let name = if retain_custom_name {
                name.admit(ctx, "Rhino custom unit name")?
            } else {
                String::new()
            };
            UnitSystem::custom(scale, name).ok_or_else(|| {
                FramingError::structural(reader.position(), "custom unit scale is invalid")
            })?
        }
        255 => UnitSystem::Unset,
        value => StandardUnit::from_value(value)
            .map(UnitSystem::Standard)
            .ok_or_else(|| {
                FramingError::structural(reader.position(), "unknown unit enum value")
            })?,
    };
    let absolute_tolerance_millimeters = match (absolute, unit.millimeters_per_unit()) {
        (Some(absolute), Some(scale)) => {
            Some(PositiveLength::new(absolute.get() * scale).ok_or_else(|| {
                FramingError::structural(reader.position(), "scaled absolute tolerance is invalid")
            })?)
        }
        _ => None,
    };
    let has_trailing = reader.remaining() > 0;
    reader.skip_remaining()?;
    Ok((
        UnitsAndTolerances {
            unit,
            absolute_tolerance: absolute,
            absolute_tolerance_millimeters,
            angular_tolerance: angular,
            relative_tolerance: relative,
            distance_display,
        },
        has_trailing,
    ))
}

fn anonymous_payload<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    label: &str,
    warnings: &mut Diagnostics,
) -> Result<(BoundedReader<'a>, Range<usize>), FramingError> {
    let (chunk, payload) = crate::chunks::open_long_chunk(
        data,
        reader.position(),
        reader.end(),
        archive,
        ANONYMOUS,
        format!("{label} must be a long anonymous chunk"),
    )?;
    warn_checksum(data, &chunk, &[], label, warnings)?;
    reader.advance_past(&chunk)?;
    Ok((payload, chunk.range()))
}

fn anonymous_version(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<(i32, i32), FramingError> {
    let version = (reader.i32()?, reader.i32()?);
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            format!("{label} version is unsupported"),
        ));
    }
    Ok(version)
}

fn non_nil_uuid(id: Uuid) -> Option<Uuid> {
    (!id.is_nil()).then_some(id)
}

fn parse_plugin_list(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<PluginReference>, FramingError> {
    let ((plugins, mut untyped_suffix), outer_trailing) =
        read_record_body_checked(data, record, |reader| {
            let version = packed(reader)?;
            if version.0 != 1 {
                return Err(FramingError::unsupported(
                    reader.position(),
                    "unsupported plugin-list version",
                ));
            }
            let mut untyped_suffix = version.1 > 0;
            let count = reader.checked_count(1, MAX_ARRAY_ITEMS)?;
            let mut plugins = Vec::with_capacity(count);
            for _ in 0..count {
                let (mut payload, range) =
                    anonymous_payload(data, reader, archive, "plugin reference", warnings)?;
                let ref_version = anonymous_version(&mut payload, "plugin reference")?;
                let id = uuid(&mut payload)?;
                let plugin_type = payload.i32()?;
                let name = utf16_retained(ctx, &mut payload, "Rhino plugin name")?;
                let plugin_version = utf16_retained(ctx, &mut payload, "Rhino plugin version")?;
                let filename = utf16_retained(ctx, &mut payload, "Rhino plugin filename")?;
                let developer = if ref_version.1 >= 1 {
                    Some(PluginDeveloper {
                        organization: utf16_retained(
                            ctx,
                            &mut payload,
                            "Rhino plugin developer organization",
                        )?,
                        address: utf16_retained(
                            ctx,
                            &mut payload,
                            "Rhino plugin developer address",
                        )?,
                        country: utf16_retained(
                            ctx,
                            &mut payload,
                            "Rhino plugin developer country",
                        )?,
                        phone: utf16_retained(ctx, &mut payload, "Rhino plugin developer phone")?,
                        email: utf16_retained(ctx, &mut payload, "Rhino plugin developer email")?,
                        website: utf16_retained(
                            ctx,
                            &mut payload,
                            "Rhino plugin developer website",
                        )?,
                        update_url: utf16_retained(
                            ctx,
                            &mut payload,
                            "Rhino plugin developer update URL",
                        )?,
                        fax: utf16_retained(ctx, &mut payload, "Rhino plugin developer fax")?,
                    })
                } else {
                    None
                };
                let sdk = if ref_version.1 >= 2 {
                    Some(PluginSdk {
                        platform: payload.i32()?,
                        version: payload.i32()?,
                        service_release: payload.i32()?,
                    })
                } else {
                    None
                };
                if ref_version.1 > 2 || payload.remaining() > 0 {
                    untyped_suffix = true;
                }
                payload.skip_remaining()?;
                plugins.push(PluginReference {
                    source: SourceRange { range },
                    version: ref_version,
                    uuid: id,
                    plugin_type,
                    name,
                    plugin_version,
                    filename,
                    developer,
                    sdk,
                });
            }
            Ok((plugins, untyped_suffix))
        })?;
    untyped_suffix |= outer_trailing;
    if untyped_suffix {
        warnings.push_coded(
            crate::loss::RhinoLossCode::SettingsRecordNotTyped,
            format_args!(
                "settings plugin list record {PLUGIN_LIST:#x} contains untyped fields beyond version 1.0/1.2"
            ),
        );
    }
    Ok(plugins)
}

/// Parses and validates the earth-anchor chunk, applying the unset-zero reset
/// from `opennurbs_3dm_settings.cpp:4535-4546`.
fn parse_earth_anchor<'a>(
    ctx: &DecodeContext<'_>,
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
) -> Result<(Option<EarthAnchor>, bool), FramingError> {
    let (mut payload, _) = anonymous_payload(data, reader, archive, "earth anchor", warnings)?;
    let version = anonymous_version(&mut payload, "earth anchor")?;
    let latitude = payload.f64()?;
    let longitude = payload.f64()?;
    let elevation = payload.f64()?;
    let model_point = point(&mut payload)?.0.get();
    let model_north = vector(&mut payload)?.0.get();
    let model_east = vector(&mut payload)?.0.get();
    let minor1 = if version.1 >= 1 {
        let legacy_elevation_reference = payload.i32()?;
        let anchor_uuid = non_nil_uuid(uuid(&mut payload)?);
        let name = utf16_deferred(&mut payload)?;
        let description = utf16_deferred(&mut payload)?;
        let url = utf16_deferred(&mut payload)?;
        let url_tag = utf16_deferred(&mut payload)?;
        Some((
            legacy_elevation_reference,
            anchor_uuid,
            name,
            description,
            url,
            url_tag,
        ))
    } else {
        None
    };
    let earth_coordinate_system = if version.1 >= 2 {
        Some(payload.i32()?)
    } else {
        None
    };
    let untyped_suffix = version.1 > 2 || payload.remaining() > 0;
    payload.skip_remaining()?;
    if !latitude.is_finite() || !longitude.is_finite() || !elevation.is_finite() {
        warnings.push(format_args!(
            "earth anchor coordinates are not finite; the anchor is left out"
        ));
        return Ok((None, untyped_suffix));
    }
    let legacy_zero = version.1 < 2 && latitude == 0.0 && longitude == 0.0 && elevation == 0.0;
    if legacy_zero && writer_version.is_none() {
        warnings.push_coded(
            crate::loss::RhinoLossCode::SourceWriterStampUnverified,
            format_args!(
                "earth anchor (0, 0, 0) on minor < 2 treated as unset because archive has no writer-version stamp"
            ),
        );
        return Ok((None, untyped_suffix));
    }
    if (legacy_zero && writer_version.is_some_and(|version| version <= 2_348_834_428))
        || crate::wire::is_unset(latitude)
        || crate::wire::is_unset(longitude)
        || crate::wire::is_unset(elevation)
    {
        return Ok((None, untyped_suffix));
    }
    let (legacy_elevation_reference, anchor_uuid, name, description, url, url_tag) = match minor1 {
        Some((elevation_ref, id, name, description, url, url_tag)) => (
            Some(elevation_ref),
            id,
            Some(name.admit(ctx, "Rhino earth anchor name")?),
            Some(description.admit(ctx, "Rhino earth anchor description")?),
            Some(url.admit(ctx, "Rhino earth anchor URL")?),
            Some(url_tag.admit(ctx, "Rhino earth anchor URL tag")?),
        ),
        None => (None, None, None, None, None, None),
    };
    Ok((
        Some(EarthAnchor {
            version,
            latitude,
            longitude,
            elevation,
            model_point,
            model_north,
            model_east,
            legacy_elevation_reference,
            anchor_uuid,
            name,
            description,
            url,
            url_tag,
            earth_coordinate_system,
        }),
        untyped_suffix,
    ))
}

fn parse_io_settings<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(IoSettings, bool), FramingError> {
    let (mut payload, _) = anonymous_payload(data, reader, archive, "IO settings", warnings)?;
    let version = anonymous_version(&mut payload, "IO settings")?;
    let save_texture_bitmaps = payload.bool()?;
    let linked_idef_update_policy = payload.i32()?;
    let untyped_suffix = version.1 > 0 || payload.remaining() > 0;
    payload.skip_remaining()?;
    Ok((
        IoSettings {
            version,
            save_texture_bitmaps,
            linked_idef_update_policy,
        },
        untyped_suffix,
    ))
}

fn parse_subd_display_parameters<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(SubDDisplayParameters, bool), FramingError> {
    let (mut payload, _) =
        anonymous_payload(data, reader, archive, "SubD display parameters", warnings)?;
    let version = anonymous_version(&mut payload, "SubD display parameters")?.1;
    let display_density = payload.i32()?.cast_unsigned();
    let mesh_location = payload.i32()?.cast_unsigned();
    let display_density_is_absolute = if version >= 2 {
        Some(payload.bool()?)
    } else {
        None
    };
    let compute_curvature = if version >= 3 {
        Some(payload.bool()?)
    } else {
        None
    };
    let untyped_suffix = version > 3 || payload.remaining() > 0;
    payload.skip_remaining()?;
    Ok((
        SubDDisplayParameters {
            version,
            display_density,
            mesh_location,
            display_density_is_absolute,
            compute_curvature,
        },
        untyped_suffix,
    ))
}

pub(crate) fn parse_mesh_parameters<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    allow_future_minor: bool,
    warnings: &mut Diagnostics,
) -> Result<(MeshParameters, Option<Range<usize>>), FramingError> {
    parse_mesh_parameters_checked(data, reader, archive, allow_future_minor, warnings)
        .map(|(params, subd_range, _)| (params, subd_range))
}

fn parse_mesh_parameters_checked<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    allow_future_minor: bool,
    warnings: &mut Diagnostics,
) -> Result<(MeshParameters, Option<Range<usize>>, bool), FramingError> {
    let version = packed(reader)?;
    if version.0 != 1 || (!allow_future_minor && version.1 > 5) {
        return Err(FramingError::unsupported(
            reader.position(),
            "unsupported mesh-parameters version",
        ));
    }
    let compute_curvature = reader.i32()? != 0;
    let simple_planes = reader.i32()? != 0;
    let refine = reader.i32()? != 0;
    let jagged_seams = reader.i32()? != 0;
    let obsolete_weld = reader.i32()?;
    let tolerance = read_finite(reader, "mesh tolerance")?;
    let min_edge_length = read_finite(reader, "minimum mesh edge length")?;
    let max_edge_length = read_finite(reader, "maximum mesh edge length")?;
    let grid_aspect_ratio = read_finite(reader, "mesh grid aspect ratio")?;
    let grid_min_count = reader.i32()?;
    let grid_max_count = reader.i32()?;
    let grid_angle_radians = read_finite(reader, "mesh grid angle")?;
    let grid_amplification = read_finite(reader, "mesh grid amplification")?;
    let refine_angle_radians = read_finite(reader, "mesh refine angle")?;
    let obsolete_combine_angle = read_finite(reader, "mesh combine angle")?;
    let face_type = reader.i32()?;
    let texture_range = if version.1 >= 1 {
        Some(reader.i32()?.cast_unsigned())
    } else {
        None
    };
    let (custom_settings, relative_tolerance) = if version.1 >= 2 {
        (
            Some(reader.bool()?),
            Some(read_finite(reader, "mesh relative tolerance")?),
        )
    } else {
        (None, None)
    };
    let mesher = if version.1 >= 3 {
        Some(reader.u8()?)
    } else {
        None
    };
    let custom_settings_enabled = if version.1 >= 4 {
        Some(reader.bool()?)
    } else {
        None
    };
    let subd_start = reader.position();
    let (subd, subd_range, subd_untyped_suffix) = if version.1 >= 5 {
        let (value, untyped) = parse_subd_display_parameters(data, reader, archive, warnings)?;
        (Some(value), Some(subd_start..reader.position()), untyped)
    } else {
        (None, None, false)
    };
    let untyped_suffix = version.1 > 5 || subd_untyped_suffix;
    Ok((
        MeshParameters {
            version,
            generation: MeshGenerationFlags {
                compute_curvature,
                simple_planes,
            },
            refinement: MeshRefinementFlags {
                refine,
                jagged_seams,
            },
            obsolete_weld,
            tolerance,
            min_edge_length,
            max_edge_length,
            grid_aspect_ratio,
            grid_min_count,
            grid_max_count,
            grid_angle_radians,
            grid_amplification,
            refine_angle_radians,
            obsolete_combine_angle,
            face_type,
            texture_range,
            custom_settings,
            relative_tolerance,
            mesher,
            custom_settings_enabled,
            subd,
        },
        subd_range,
        untyped_suffix,
    ))
}

fn parse_settings_attributes(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
) -> Result<SettingsAttributes, FramingError> {
    let ((parsed, mut untyped_suffix), outer_trailing) =
        read_record_body_checked(data, record, |reader| {
            let version = packed(reader)?;
            if version.0 != 1 {
                return Err(FramingError::unsupported(
                    reader.position(),
                    "unsupported settings-attributes version",
                ));
            }
            let mut untyped_suffix = version.1 > 7;
            let linetype_display_scale = read_finite(reader, "linetype display scale")?;
            let current_plot_color = color(reader)?;
            let current_plot_color_source = reader.i32()?;
            let current_linetype_index = reader.i32()?;
            let current_linetype_source = reader.i32()?;
            let page_units = if version.1 >= 1 {
                let (mut payload, _) = anonymous_payload(
                    data,
                    reader,
                    archive,
                    "settings-attributes page units",
                    warnings,
                )?;
                let wrapper_version =
                    anonymous_version(&mut payload, "settings-attributes page-units wrapper")?;
                let (units, suffix) =
                    parse_units_reader_checked(ctx, &mut payload, true, Some(warnings))?;
                untyped_suffix |= wrapper_version.1 > 0 || suffix;
                Some(units)
            } else {
                None
            };
            let active_view_uuid = if version.1 >= 2 {
                non_nil_uuid(uuid(reader)?)
            } else {
                None
            };
            let (model_basepoint, earth_anchor) = if version.1 >= 3 {
                let basepoint = point(reader)?.0.get();
                let (anchor, suffix) =
                    parse_earth_anchor(ctx, data, reader, archive, writer_version, warnings)?;
                untyped_suffix |= suffix;
                (Some(basepoint), anchor)
            } else {
                (None, None)
            };
            let save_texture_bitmaps = if version.1 >= 4 {
                Some(reader.bool()?)
            } else {
                None
            };
            let io_settings = if version.1 >= 5 {
                let (io, suffix) = parse_io_settings(data, reader, archive, warnings)?;
                untyped_suffix |= suffix;
                Some(io)
            } else {
                None
            };
            let custom_render_mesh = if version.1 >= 6 {
                let (mesh, _, suffix) =
                    parse_mesh_parameters_checked(data, reader, archive, false, warnings)?;
                untyped_suffix |= suffix;
                Some(mesh)
            } else {
                None
            };
            let current_uuids = if version.1 >= 7 {
                Some(SettingsCurrentUuids {
                    layer: non_nil_uuid(uuid(reader)?),
                    render_material: non_nil_uuid(uuid(reader)?),
                    line_pattern: non_nil_uuid(uuid(reader)?),
                    text_style: non_nil_uuid(uuid(reader)?),
                    dimension_style: non_nil_uuid(uuid(reader)?),
                    hatch_pattern: non_nil_uuid(uuid(reader)?),
                })
            } else {
                None
            };
            Ok((
                SettingsAttributes {
                    source: SourceRange {
                        range: record.range.clone(),
                    },
                    version,
                    linetype_display_scale,
                    current_plot_color,
                    current_plot_color_source,
                    current_linetype_index,
                    current_linetype_source,
                    page_units,
                    active_view_uuid,
                    model_basepoint,
                    earth_anchor,
                    save_texture_bitmaps,
                    io_settings,
                    custom_render_mesh,
                    current_uuids,
                },
                untyped_suffix,
            ))
        })?;
    untyped_suffix |= outer_trailing;
    if untyped_suffix {
        warnings.push_coded(
            crate::loss::RhinoLossCode::SettingsRecordNotTyped,
            format_args!(
                "settings attributes record {ATTRIBUTES:#x} contains untyped fields beyond version 1.7"
            ),
        );
    }
    Ok(parsed)
}

fn parse_mesh_record(
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(SourceRange, MeshParameters), FramingError> {
    let ((parameters, mut untyped_suffix), outer_trailing) =
        read_record_body_checked(data, record, |reader| {
            let (parameters, _, untyped_suffix) =
                parse_mesh_parameters_checked(data, reader, archive, true, warnings)?;
            Ok((parameters, untyped_suffix))
        })?;
    untyped_suffix |= outer_trailing;
    if untyped_suffix {
        let label = if record.typecode == RENDER_MESH {
            "render mesh"
        } else {
            "analysis mesh"
        };
        warnings.push_coded(
            crate::loss::RhinoLossCode::SettingsRecordNotTyped,
            format_args!(
                "settings {label} record {:#x} contains untyped fields beyond version 1.5",
                record.typecode
            ),
        );
    }
    Ok((
        SourceRange {
            range: record.range.clone(),
        },
        parameters,
    ))
}

#[derive(Clone, Copy)]
pub(crate) enum RenderingAttributesKind {
    Layer,
    Object,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderingAttributes {
    pub(crate) range: Range<usize>,
    pub(crate) values: Result<RenderingValues, FramingError>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RenderingValues {
    pub(crate) materials: Vec<RenderingMaterial>,
    pub(crate) mappings: Vec<RenderingMapping>,
    pub(crate) casts_shadows: Option<bool>,
    pub(crate) receives_shadows: Option<bool>,
    pub(crate) advanced_texture_preview: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderingMaterial {
    pub(crate) plugin: Uuid,
    pub(crate) front: Uuid,
    pub(crate) back_face: Option<(Uuid, u8)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderingMapping {
    pub(crate) plugin: Uuid,
    pub(crate) channels: Vec<RenderingChannel>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderingChannel {
    pub(crate) mapping_channel_id: i32,
    pub(crate) mapping: Uuid,
    pub(crate) object_transform: Option<[[f64; 4]; 4]>,
}

fn rendering_chunk(
    reader: &BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
) -> Result<crate::chunks::Chunk, FramingError> {
    crate::chunks::anonymous_chunk(reader, archive, format!("{label} must be anonymous"))
}

fn rendering_count(reader: &mut BoundedReader<'_>) -> Result<usize, FramingError> {
    let count = reader.i32()?;
    checked_count_bytes(
        count,
        1,
        reader.remaining(),
        MAX_ARRAY_ITEMS,
        reader.position(),
    )
}

fn rendering_checksum(note: Option<String>, warnings: &mut Diagnostics) {
    if let Some(note) = note {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{note}"),
        );
    }
}

pub(crate) fn read_rendering_channel(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(Range<usize>, RenderingChannel), FramingError> {
    let chunk = rendering_chunk(reader, archive, "rendering mapping channel")?;
    rendering_checksum(checksum_note(data, &chunk, &[])?, warnings);
    let mut payload = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
    let major_offset = payload.position();
    if payload.i32()? != 1 {
        return Err(FramingError::unsupported(
            major_offset,
            "unsupported rendering mapping channel version",
        ));
    }
    let minor_offset = payload.position();
    let minor = payload.i32()?;
    if minor < 0 {
        return Err(FramingError::unsupported(
            minor_offset,
            "unsupported rendering mapping channel version",
        ));
    }
    let mapping_channel_id = payload.i32()?;
    let mapping = uuid(&mut payload)?;
    let object_transform = if minor >= 1 {
        let mut rows = [[0.0; 4]; 4];
        for value in rows.iter_mut().flatten() {
            *value = payload.f64()?;
        }
        Some(rows)
    } else {
        None
    };
    payload.skip_remaining()?;
    reader.advance_past(&chunk)?;
    Ok((
        chunk.range(),
        RenderingChannel {
            mapping_channel_id,
            mapping,
            object_transform,
        },
    ))
}

pub(crate) fn parse_rendering_attributes(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    kind: RenderingAttributesKind,
    warnings: &mut Diagnostics,
) -> Result<RenderingAttributes, FramingError> {
    let start = reader.position();
    let chunk = rendering_chunk(reader, archive, "rendering attributes")?;
    let mut payload = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
    let major = payload.i32()?;
    let minor = payload.i32()?;
    let object = matches!(kind, RenderingAttributesKind::Object);
    if major != 1 || minor < 0 || (object && minor < 1) {
        return Err(FramingError::unsupported(
            payload.position(),
            "unsupported rendering-attributes version",
        ));
    }
    let mut values = RenderingValues::default();
    let mut non_finite = None;
    let mut children = Vec::new();
    for _ in 0..rendering_count(&mut payload)? {
        let material = rendering_chunk(&payload, archive, "rendering material reference")?;
        let mut material_payload =
            BoundedReader::new(data, material.body().start, material.body().end)?;
        let material_major = material_payload.i32()?;
        let material_minor = material_payload.i32()?;
        if material_major != 1 || material_minor < 0 {
            return Err(FramingError::unsupported(
                material_payload.position(),
                "unsupported rendering material reference version",
            ));
        }
        let plugin = uuid(&mut material_payload)?;
        let front = uuid(&mut material_payload)?;
        let mut obsolete_mappings = Vec::new();
        for _ in 0..rendering_count(&mut material_payload)? {
            let offset = material_payload.position();
            let (range, channel) =
                read_rendering_channel(data, &mut material_payload, archive, warnings)?;
            if channel
                .object_transform
                .is_some_and(|rows| !rows.as_flattened().iter().all(|value| value.is_finite()))
            {
                return Err(FramingError::structural(
                    offset,
                    "transform contains a nonfinite value",
                ));
            }
            obsolete_mappings.push(range);
        }
        let back_face = if material_minor >= 1 {
            let back = uuid(&mut material_payload)?;
            let source = material_payload.u8()?;
            material_payload.skip(3)?;
            Some((back, source))
        } else {
            None
        };
        material_payload.skip_remaining()?;
        rendering_checksum(
            checksum_note(data, &material, &obsolete_mappings)?,
            warnings,
        );
        values.materials.push(RenderingMaterial {
            plugin,
            front,
            back_face,
        });
        children.push(material.range());
        payload.advance_past(&material)?;
    }
    if object {
        for _ in 0..rendering_count(&mut payload)? {
            let mapping = rendering_chunk(&payload, archive, "rendering mapping reference")?;
            let mut mapping_payload =
                BoundedReader::new(data, mapping.body().start, mapping.body().end)?;
            let mapping_major = mapping_payload.i32()?;
            let mapping_minor_offset = mapping_payload.position();
            let mapping_minor = mapping_payload.i32()?;
            if mapping_major != 1 || mapping_minor < 0 {
                return Err(FramingError::unsupported(
                    mapping_minor_offset,
                    "unsupported rendering mapping reference version",
                ));
            }
            let plugin = uuid(&mut mapping_payload)?;
            let mut channels = Vec::new();
            let mut channel_ranges = Vec::new();
            for _ in 0..rendering_count(&mut mapping_payload)? {
                let offset = mapping_payload.position();
                let (range, channel) =
                    read_rendering_channel(data, &mut mapping_payload, archive, warnings)?;
                if channel
                    .object_transform
                    .is_some_and(|rows| !rows.as_flattened().iter().all(|value| value.is_finite()))
                {
                    non_finite.get_or_insert(offset);
                }
                channel_ranges.push(range);
                channels.push(channel);
            }
            mapping_payload.skip_remaining()?;
            rendering_checksum(checksum_note(data, &mapping, &channel_ranges)?, warnings);
            values.mappings.push(RenderingMapping { plugin, channels });
            children.push(mapping.range());
            payload.advance_past(&mapping)?;
        }
        if minor >= 2 {
            if !payload.bool()? {
                values.casts_shadows = Some(false);
            }
            if !payload.bool()? {
                values.receives_shadows = Some(false);
            }
        }
        if minor >= 3 && payload.bool()? {
            values.advanced_texture_preview = Some(true);
        }
    }
    payload.skip_remaining()?;
    rendering_checksum(checksum_note(data, &chunk, &children)?, warnings);
    reader.advance_past(&chunk)?;
    Ok(RenderingAttributes {
        range: start..reader.position(),
        values: match non_finite {
            Some(offset) => Err(FramingError::structural(
                offset,
                "texture transform is not finite",
            )),
            None => Ok(values),
        },
    })
}

fn begin_direct_object<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    label: &str,
) -> Result<(crate::chunks::Chunk, BoundedReader<'a>, (i32, i32)), FramingError> {
    crate::chunks::open_versioned_anonymous(
        data,
        reader.position(),
        reader.end(),
        archive,
        format!("{label} must be an object chunk"),
    )
}

fn skip_model_attributes(
    data: &[u8],
    payload: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Range<usize>, FramingError> {
    let chunk = crate::chunks::long_chunk_at(
        data,
        payload.position(),
        payload.end(),
        archive,
        MODEL_ATTRIBUTES,
        "missing model-component attributes chunk",
    )?;
    if let Some(warning) = checksum_note(data, &chunk, &[])? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{warning}"),
        );
    }
    payload.advance_past(&chunk)?;
    Ok(chunk.range())
}

pub(crate) fn read_linetype_segments(
    reader: &mut BoundedReader<'_>,
    mut segment: impl FnMut(FiniteReal, u32),
) -> Result<(), FramingError> {
    let count = reader.i32()?;
    let bytes = checked_count_bytes(
        count,
        12,
        reader.remaining(),
        MAX_ARRAY_ITEMS,
        reader.position(),
    )?;
    for _ in 0..bytes / 12 {
        let length = read_finite(reader, "linetype segment length")?;
        segment(length, reader.u32()?);
    }
    Ok(())
}

pub(crate) struct LinetypeStyle {
    pub(crate) line_cap: u8,
    pub(crate) line_join: u8,
    pub(crate) width: FiniteReal,
    pub(crate) width_units: u8,
    pub(crate) always_model_distance: bool,
}

impl Default for LinetypeStyle {
    fn default() -> Self {
        Self {
            line_cap: 0,
            line_join: 0,
            width: FiniteReal::ONE,
            width_units: 0,
            always_model_distance: false,
        }
    }
}

pub(crate) fn read_linetype_style(
    reader: &mut BoundedReader<'_>,
    minor: i32,
    mut taper: impl FnMut([f64; 2]),
) -> Result<LinetypeStyle, FramingError> {
    let mut style = LinetypeStyle::default();
    let mut item = if minor >= 1 { reader.u8()? } else { 0 };
    if item == 1 {
        style.line_cap = reader.u8()?;
        item = reader.u8()?;
    }
    if item == 2 {
        style.line_join = reader.u8()?;
        item = reader.u8()?;
    }
    if minor >= 2 {
        if item == 3 {
            style.width = read_finite(reader, "linetype width")?;
            item = reader.u8()?;
        }
        if item == 4 {
            style.width_units = reader.u8()?;
            item = reader.u8()?;
        }
        if item == 5 {
            let count = reader.i32()?;
            let bytes = checked_count_bytes(
                count,
                16,
                reader.remaining(),
                MAX_ARRAY_ITEMS,
                reader.position(),
            )?;
            for _ in 0..bytes / 16 {
                taper([reader.f64()?, reader.f64()?]);
            }
            item = reader.u8()?;
        }
    }
    if minor >= 3 && item == 6 {
        style.always_model_distance = reader.bool()?;
        let _next_item = reader.u8()?;
    }
    Ok(style)
}

pub(crate) fn parse_direct_linetype<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<EmbeddedDescriptor, FramingError> {
    let (chunk, mut payload, version) =
        begin_direct_object(data, reader, archive, "embedded linetype")?;
    let mut children = Vec::new();
    if !matches!(version.0, 1 | 2) || version.1 < 0 {
        return Err(FramingError::unsupported(
            payload.position(),
            "unsupported embedded linetype version",
        ));
    }
    if version.0 == 1 {
        payload.i32()?;
        utf16_deferred(&mut payload)?;
        read_linetype_segments(&mut payload, |_, _| {})?;
        if version.1 >= 1 {
            uuid(&mut payload)?;
        }
    } else {
        children.push(skip_model_attributes(
            data,
            &mut payload,
            archive,
            warnings,
        )?);
        read_linetype_segments(&mut payload, |_, _| {})?;
        read_linetype_style(&mut payload, version.1, |_| {})?;
    }
    payload.skip_remaining()?;
    if let Some(warning) = checksum_note(data, &chunk, &children)? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{warning}"),
        );
    }
    reader.advance_past(&chunk)?;
    Ok(EmbeddedDescriptor {
        source: SourceRange {
            range: chunk.range(),
        },
        version,
    })
}

pub(crate) fn parse_direct_section_style<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<EmbeddedDescriptor, FramingError> {
    let (chunk, mut payload, version) =
        begin_direct_object(data, reader, archive, "embedded section style")?;
    if version.0 != 1 {
        return Err(FramingError::unsupported(
            payload.position(),
            "unsupported embedded section-style version",
        ));
    }
    let mut children = Vec::new();
    children.push(skip_model_attributes(
        data,
        &mut payload,
        archive,
        warnings,
    )?);
    // ON_SectionStyle::Read() is an ordered cascade, not a general item
    // loop. Each recognized item reads the next item ID and only the later
    // IDs in the cascade can consume it. A duplicate or out-of-order ID has
    // no source-defined value width and remains bounded suffix data.
    let mut item = payload.u8()?;
    if item == 1 {
        payload.skip(1)?;
        item = payload.u8()?;
    }
    if item == 2 {
        payload.skip(8)?;
        item = payload.u8()?;
    }
    if item == 3 {
        payload.skip(1)?;
        item = payload.u8()?;
    }
    if item == 4 {
        payload.skip(8)?;
        item = payload.u8()?;
    }
    if item == 5 {
        let value = payload.f64()?;
        if !value.is_finite() {
            return Err(FramingError::structural(
                payload.position(),
                "section-style value is not finite",
            ));
        }
        item = payload.u8()?;
    }
    if item == 6 {
        payload.skip(1)?;
        item = payload.u8()?;
    }
    if item == 7 {
        payload.skip(4)?;
        item = payload.u8()?;
    }
    if item == 8 {
        let value = payload.f64()?;
        if !value.is_finite() {
            return Err(FramingError::structural(
                payload.position(),
                "section-style value is not finite",
            ));
        }
        item = payload.u8()?;
    }
    if item == 9 {
        let value = payload.f64()?;
        if !value.is_finite() {
            return Err(FramingError::structural(
                payload.position(),
                "section-style value is not finite",
            ));
        }
        item = payload.u8()?;
    }
    if item == 10 {
        payload.skip(8)?;
        item = payload.u8()?;
    }
    if item == 11 {
        children.push(
            parse_direct_linetype(data, &mut payload, archive, warnings)?
                .source
                .range,
        );
        let _next_item = payload.u8()?;
    }
    payload.skip_remaining()?;
    if let Some(warning) = checksum_note(data, &chunk, &children)? {
        warnings.push_coded(
            crate::loss::RhinoLossCode::IntegrityFailure,
            format_args!("{warning}"),
        );
    }
    reader.advance_past(&chunk)?;
    Ok(EmbeddedDescriptor {
        source: SourceRange {
            range: chunk.range(),
        },
        version,
    })
}

fn push_layer_extension_item(items: &mut Vec<u8>, item: u8) {
    items.push(item);
}

fn parse_layer(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(LayerRecord, bool), FramingError> {
    let (class, userdata) =
        parse_class_wrapper_with_userdata(data, record.body(), archive, warnings)?;
    if class.class_uuid != ON_LAYER_UUID {
        return Err(FramingError::Structural {
            offset: record.range.start,
            message: format!("layer record has class UUID {}", class.class_uuid),
        });
    }
    let mut reader = BoundedReader::new(
        data,
        class.class_data_range.start,
        class.class_data_range.end,
    )?;
    let version = packed(&mut reader)?;
    if version.0 != 1 || version.1 > 15 {
        return Err(FramingError::unsupported(
            reader.position(),
            "unsupported layer version",
        ));
    }
    let obsolete_mode = reader.i32()?;
    let index = reader.i32()?;
    let iges_level = reader.i32().map(|value| (value != -1).then_some(value))?;
    let render_material_index = reader.i32()?;
    let _obsolete_model_index = reader.i32()?;
    let layer_color = color(&mut reader)?;
    let _obsolete_line_style = reader.i16()?;
    let _obsolete_line_style_index = reader.i16()?;
    let _obsolete_thickness = read_finite(&mut reader, "layer thickness")?;
    let _obsolete_scale = read_finite(&mut reader, "layer scale")?;
    let name = utf16_retained(ctx, &mut reader, "Rhino layer name")?;
    let visible = if version.1 >= 1 {
        reader.bool_with_writer_version(writer_version)?
    } else {
        obsolete_mode != 1
    };
    let linetype_index = (version.1 >= 2).then(|| reader.i32()).transpose()?;
    let plot = if version.1 >= 3 {
        let color = color(&mut reader)?;
        Some(LayerPlot {
            color,
            weight_mm: read_finite(&mut reader, "plot weight")?,
        })
    } else {
        None
    };
    let locked = if version.1 >= 4 {
        reader.bool_with_writer_version(writer_version)?
    } else {
        obsolete_mode == 2
    };
    let serialized_id = (version.1 >= 5).then(|| uuid(&mut reader)).transpose()?;
    let id = serialized_id.filter(|id| !id.is_nil());
    let parent_compatible =
        writer_version.is_some_and(|version| version > 200_505_110) || version.1 >= 7;
    if version.1 >= 6 && writer_version.is_none() {
        let detail = if version.1 == 6 {
            "layer parent link and expanded state were not read because the archive has no writer-version stamp"
        } else {
            "layer parent link and expanded state were read without a writer-version stamp"
        };
        losses.push(
            crate::loss::RhinoLossCode::SourceWriterStampUnverified.note(format_args!("{detail}")),
        );
    }
    let hierarchy = if version.1 >= 6 && parent_compatible {
        Some(LayerHierarchy {
            parent_id: uuid(&mut reader)?,
            expanded: reader.bool_with_writer_version(writer_version)?,
        })
    } else {
        None
    };
    let rendering = if version.1 >= 7 {
        Some(
            parse_rendering_attributes(
                data,
                &mut reader,
                archive,
                RenderingAttributesKind::Layer,
                warnings,
            )
            .map_err(|error| match error {
                FramingError::Resource(_) => error,
                other => FramingError::structural(reader.position(), format!("rendering: {other}")),
            })?,
        )
    } else {
        None
    };
    let display_material_id = (version.1 >= 8)
        .then(|| uuid(&mut reader))
        .transpose()
        .map_err(|error| {
            FramingError::structural(reader.position(), format!("display material: {error}"))
        })?;
    if version.1 == 9 {
        reader.skip(2)?;
    }
    let mut layer = LayerRecord {
        source: SourceRange {
            range: record.range.clone(),
        },
        index,
        iges_level,
        render_material_index,
        color: layer_color,
        name,
        description: None,
        visible,
        locked,
        id,
        hierarchy,
        linetype_index,
        plot,
        display_material_id,
        no_clipping_planes: None,
        visible_in_new_details: None,
        rendering,
        extension_items: Vec::new(),
        embedded_linetype: None,
        embedded_section_style: None,
        per_viewport_settings: Vec::new(),
    };
    let mut source_requires_opaque = serialized_id.is_some_and(super::wire::Uuid::is_nil);
    if let Some(descriptor) = userdata_records(
        &userdata,
        LAYER_EXTENSIONS,
        LAYER_EXTENSIONS,
        UserdataSource::Any,
    )
    .next()
    {
        let warnings_before = warnings.len();
        let parsed = parse_layer_extensions(
            data,
            descriptor,
            archive,
            layer.hierarchy.map(|hierarchy| hierarchy.parent_id),
            warnings,
        );
        let damaged = warnings[warnings_before..]
            .iter()
            .any(|warning| warning.code == Some(crate::loss::RhinoLossCode::IntegrityFailure));
        match warnings.optional(
            parsed,
            None,
            format_args!(
                "layer per-viewport userdata at offset {} could not be transferred",
                descriptor.range.start
            ),
        )? {
            Some(settings) => {
                layer.per_viewport_settings = settings;
                source_requires_opaque |= damaged;
            }
            None => source_requires_opaque = true,
        }
    }
    if version.1 >= 10 {
        // ON_Layer::Read() consumes extension IDs through an ascending,
        // version-gated cascade. A duplicate, out-of-order, or future ID is
        // consumed only as an ID; its value has no generic width.
        let mut item = reader.u8()?;
        if item == 28 {
            push_layer_extension_item(&mut layer.extension_items, item);
            layer.no_clipping_planes = Some(reader.bool_with_writer_version(writer_version)?);
            read_uuid_list(&mut reader, archive)?;
            item = reader.u8()?;
        }
        if version.1 > 10 {
            if item == 29 {
                push_layer_extension_item(&mut layer.extension_items, item);
                reader.skip(4)?;
                item = reader.u8()?;
            }
            if item == 30 {
                push_layer_extension_item(&mut layer.extension_items, item);
                read_finite(&mut reader, "layer extension value")?;
                item = reader.u8()?;
            }
            if item == 31 {
                push_layer_extension_item(&mut layer.extension_items, item);
                read_finite(&mut reader, "layer extension value")?;
                item = reader.u8()?;
            }
        }
        if version.1 > 11 && item == 32 {
            push_layer_extension_item(&mut layer.extension_items, item);
            reader.skip(1)?;
            item = reader.u8()?;
        }
        if version.1 > 12 && item == 33 {
            push_layer_extension_item(&mut layer.extension_items, item);
            layer.embedded_linetype =
                Some(parse_direct_linetype(data, &mut reader, archive, warnings)?);
            source_requires_opaque = true;
            item = reader.u8()?;
        }
        if version.1 > 13 && item == 34 {
            push_layer_extension_item(&mut layer.extension_items, item);
            layer.visible_in_new_details = Some(reader.bool_with_writer_version(writer_version)?);
            item = reader.u8()?;
        }
        if version.1 > 14 {
            if item == 35 {
                push_layer_extension_item(&mut layer.extension_items, item);
                layer.embedded_section_style = Some(parse_direct_section_style(
                    data,
                    &mut reader,
                    archive,
                    warnings,
                )?);
                source_requires_opaque = true;
                item = reader.u8()?;
            }
            if item == 36 {
                push_layer_extension_item(&mut layer.extension_items, item);
                reader.skip(1)?;
                item = reader.u8()?;
            }
            if item == 37 {
                push_layer_extension_item(&mut layer.extension_items, item);
                let mut description = utf16_retained(ctx, &mut reader, "Rhino layer description")?;
                let trim = |character: char| {
                    matches!(
                        u32::from(character),
                        0x0001..=0x0020
                            | 0x007f
                            | 0x0080..=0x009f
                            | 0x00a0
                            | 0x2000..=0x200b
                            | 0x200e..=0x200f
                            | 0x2028..=0x202f
                            | 0x2066..=0x2069
                    )
                };
                let trimmed = description.trim_matches(trim);
                let prefix = description
                    .len()
                    .checked_sub(description.trim_start_matches(trim).len())
                    .ok_or(FramingError::Overflow {
                        offset: reader.position(),
                    })?;
                let end = prefix
                    .checked_add(trimmed.len())
                    .ok_or(FramingError::Overflow {
                        offset: reader.position(),
                    })?;
                description.truncate(end);
                description.drain(..prefix);
                layer.description = (!description.is_empty()).then_some(description);
                let _next_item = reader.u8()?;
            }
        }
    }
    reader.skip_remaining()?;
    Ok((layer, source_requires_opaque))
}

pub(crate) fn parse_metadata(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    archive: ArchiveVersion,
    tables: &[Table],
    warnings: &mut Diagnostics,
) -> Result<DocumentMetadata, CodecError> {
    let mut metadata = DocumentMetadata::default();
    let mut ids = HashSet::<Uuid>::new();
    let mut property_singletons = HashSet::<u32>::new();
    let mut setting_singletons = HashSet::<u32>::new();

    let mut opaque_records = Vec::new();
    let properties = tables
        .iter()
        .find(|table| table.typecode & !0x0000_8000 == PROPERTIES);
    let settings = tables
        .iter()
        .find(|table| table.typecode & !0x0000_8000 == SETTINGS);
    for table in properties.into_iter().chain(settings).chain(
        tables
            .iter()
            .filter(|table| !matches!(table.typecode & !0x0000_8000, PROPERTIES | SETTINGS)),
    ) {
        let table_type = table.typecode & !0x0000_8000;
        for record in &table.records {
            let singleton = match table_type {
                PROPERTIES => matches!(
                    record.typecode,
                    WRITER_VERSION | REVISION_HISTORY | NOTES | APPLICATION | AS_FILE_NAME
                ),
                SETTINGS => matches!(
                    record.typecode,
                    PLUGIN_LIST
                        | UNITS
                        | RENDER_MESH
                        | ANALYSIS_MESH
                        | ATTRIBUTES
                        | CURRENT_LAYER
                        | CURRENT_MATERIAL
                        | CURRENT_COLOR
                        | CURRENT_WIRE_DENSITY
                        | CURRENT_FONT
                        | CURRENT_DIMSTYLE
                        | MODEL_URL
                ),
                _ => false,
            };
            let duplicate_singleton = singleton
                && match table_type {
                    PROPERTIES => property_singletons.contains(&record.typecode),
                    SETTINGS => setting_singletons.contains(&record.typecode),
                    _ => false,
                };
            let result = if table_type == PROPERTIES {
                match record.typecode {
                    WRITER_VERSION => {
                        if let Some(value) = record.short_value() {
                            metadata.properties.writer_version = Some(value);
                        }
                        Ok(())
                    }
                    REVISION_HISTORY => parse_revision(ctx, data, record)
                        .map(|value| metadata.properties.revision_history = Some(value)),
                    NOTES => parse_notes(ctx, data, record)
                        .map(|value| metadata.properties.notes = Some(value)),
                    APPLICATION => parse_application(ctx, data, record)
                        .map(|value| metadata.properties.application = Some(value)),
                    AS_FILE_NAME => utf16_record(ctx, data, record, "Rhino as-file name")
                        .map(|value| metadata.properties.as_file_name = Some(value)),
                    PREVIEW | COMPRESSED_PREVIEW => {
                        metadata.properties.previews.push(PreviewDescriptor {
                            source: SourceRange {
                                range: record.range.clone(),
                            },
                            compressed: record.typecode == COMPRESSED_PREVIEW,
                        });
                        Ok(())
                    }
                    _ => Ok(()),
                }
            } else if table_type == SETTINGS {
                parse_setting(
                    ctx,
                    data,
                    record,
                    &mut metadata.settings,
                    archive,
                    metadata.properties.writer_version,
                    warnings,
                )
            } else if table_type == LAYER && record.typecode == LAYER_RECORD {
                let writer_version = metadata.properties.writer_version;
                match parse_layer(
                    ctx,
                    data,
                    record,
                    archive,
                    writer_version,
                    warnings,
                    &mut metadata.losses,
                ) {
                    Ok((layer, source_requires_opaque)) => {
                        if let Some(id) = layer.id {
                            if ids.contains(&id) {
                                warnings.push_coded(
                                    crate::loss::RhinoLossCode::DuplicateRecordResolved,
                                    format_args!(
                                        "duplicate layer UUID {id}; first record owns archive identity"
                                    ),
                                );
                            } else {
                                ids.insert(id);
                            }
                        }

                        metadata.layers.push(layer);
                        if source_requires_opaque {
                            opaque_records.push(OpaqueRecord {
                                table_typecode: table.typecode,
                                record: record.clone(),
                            });
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            } else {
                Ok(())
            };
            if result.is_ok() && singleton {
                match table_type {
                    PROPERTIES if !property_singletons.contains(&record.typecode) => {
                        property_singletons.insert(record.typecode);
                    }
                    SETTINGS if !setting_singletons.contains(&record.typecode) => {
                        setting_singletons.insert(record.typecode);
                    }
                    _ => {}
                }
                if duplicate_singleton {
                    warnings.push_coded(
                        crate::loss::RhinoLossCode::DuplicateRecordResolved,
                        format_args!(
                            "duplicate singleton metadata record {:#x}; later record wins",
                            record.typecode
                        ),
                    );
                }
            }
            if let Err(error) = result {
                let error = error.unless_limit()?;
                if matches!(table_type, PROPERTIES | SETTINGS | LAYER)
                    && (table_type != LAYER || record.typecode == LAYER_RECORD)
                {
                    opaque_records.push(OpaqueRecord {
                        table_typecode: table.typecode,
                        record: record.clone(),
                    });
                }
                warnings.push(format_args!(
                    "metadata record {:#x} at {} degraded: {}",
                    record.typecode, record.range.start, error
                ));
            }
        }
    }
    let mut layer_index_counts = std::collections::BTreeMap::<i32, usize>::new();
    for layer in &metadata.layers {
        let count = layer_index_counts.entry(layer.index).or_insert(0_usize);
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("layer index count overflow"))?;
    }
    for (index, count) in layer_index_counts {
        if count > 1 {
            warnings.push_coded(crate::loss::RhinoLossCode::DuplicateRecordResolved, format_args!(
                "duplicate layer index {index} occurs {count} times; raw indexes preserved and references resolve to the first record"
            ));
        }
    }
    metadata.opaque_records = opaque_records;
    report_layer_parent_references(&metadata.layers, warnings)?;
    Ok(metadata)
}

fn report_layer_parent_references(
    layers: &[LayerRecord],
    warnings: &mut Diagnostics,
) -> Result<(), CodecError> {
    let mut id_counts = HashMap::<Uuid, usize>::new();

    for layer in layers {
        if let Some(id) = layer.id.filter(|id| !id.is_nil()) {
            if let Some(count) = id_counts.get_mut(&id) {
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("layer parent UUID count overflow"))?;
            } else {
                id_counts.insert(id, 1_usize);
            }
        }
    }
    for layer in layers {
        let Some(parent) = layer
            .hierarchy
            .map(|hierarchy| hierarchy.parent_id)
            .filter(|parent| !parent.is_nil())
        else {
            continue;
        };
        match id_counts.get(&parent).copied() {
            None => warnings.push(format_args!(
                "layer {} references missing parent UUID {parent}",
                layer.index
            )),
            Some(1) => {}
            Some(count) => warnings.push_coded(crate::loss::RhinoLossCode::DuplicateRecordResolved, format_args!(
                "layer {} references repeated parent UUID {parent}; {count} layer records carry that UUID and reference resolves to the first record",
                layer.index
            )),
        }
    }
    Ok(())
}

fn utf16_record(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    operation: &'static str,
) -> Result<String, FramingError> {
    read_record_body(data, record, |reader| {
        utf16_retained(ctx, reader, operation)
    })
}

fn parse_setting(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    settings: &mut DocumentSettings,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
) -> Result<(), FramingError> {
    match record.typecode {
        PLUGIN_LIST => parse_plugin_list(ctx, data, record, archive, warnings).map(|plugins| {
            settings.plugins.extend(plugins);
        }),
        UNITS => parse_units(ctx, data, record, warnings).map(|value| settings.units = Some(value)),
        RENDER_MESH => parse_mesh_record(data, record, archive, warnings).map(|value| {
            settings.render_mesh = Some(value);
        }),
        ANALYSIS_MESH => parse_mesh_record(data, record, archive, warnings).map(|value| {
            settings.analysis_mesh = Some(value);
        }),
        ATTRIBUTES => {
            parse_settings_attributes(ctx, data, record, archive, writer_version, warnings).map(
                |parsed| {
                    settings.page_units = parsed.page_units.as_ref().map(|u| u.unit.clone());
                    settings.model_basepoint = parsed.model_basepoint;
                    settings.earth_anchor.clone_from(&parsed.earth_anchor);
                    settings.attributes = Some(parsed);
                },
            )
        }
        CURRENT_LAYER => {
            settings.current_layer = Some(short_index(record, "current layer")?);
            Ok(())
        }
        CURRENT_MATERIAL => read_record_body(data, record, |body| {
            let (Ok(value), Ok(source)) = (body.i32(), body.i32()) else {
                return Err(FramingError::Structural {
                    offset: record.range.start,
                    message: "current material must be a long eight-byte index/source pair"
                        .to_string(),
                });
            };
            settings.current_material = Some(SettingSelection { value, source });
            Ok(())
        }),
        CURRENT_COLOR => read_record_body(data, record, |body| {
            let (Ok(value), Ok(source)) = (body.array::<4>(), body.i32()) else {
                return Err(FramingError::Structural {
                    offset: record.range.start,
                    message: "current color must be a long color/source pair".to_string(),
                });
            };
            settings.current_color = Some(SettingSelection { value, source });
            Ok(())
        }),
        CURRENT_WIRE_DENSITY => {
            let value = record
                .short_value()
                .filter(|value| (-2..=i64::from(i32::MAX)).contains(value))
                .ok_or_else(|| FramingError::Structural {
                    offset: record.range.start,
                    message: "current wire density is not a valid short value".to_string(),
                })?;
            settings.current_wire_density = Some(value);
            Ok(())
        }
        CURRENT_FONT => {
            settings.current_font = Some(short_index(record, "current font")?);
            Ok(())
        }
        CURRENT_DIMSTYLE => {
            settings.current_dimstyle = Some(short_index(record, "current dimstyle")?);
            Ok(())
        }
        MODEL_URL => utf16_record(ctx, data, record, "Rhino model URL")
            .map(|value| settings.model_url = Some(value)),
        _ => {
            settings.unsupported.push(SettingDescriptor {
                typecode: record.typecode,
                source: SourceRange {
                    range: record.range.clone(),
                },
            });
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unscaled {
    NonFinite,
    Overflow,
}

impl Unscaled {
    /// The charge of the refusal `error`: `error` for a non-finite archive
    /// value, and `error` restated as a decoder bound for an overflow.
    pub(crate) fn charge<E: DecoderBound>(self, error: E) -> E {
        match self {
            Self::NonFinite => error,
            Self::Overflow => error.decoder_bound(),
        }
    }
}

/// Multiplies an archive coordinate by a unit scale and admits the product
/// when it is finite.
///
/// A `MillimeterScale` is finite and greater than zero, so a finite input
/// value fails only by overflow.
pub(crate) fn scaled_coordinate(
    value: f64,
    scale: MillimeterScale,
) -> Result<FiniteReal, Unscaled> {
    FiniteReal::new(value * scale.value()).ok_or(if value.is_finite() {
        Unscaled::Overflow
    } else {
        Unscaled::NonFinite
    })
}

pub(crate) fn scaled_framing_coordinate(
    value: f64,
    scale: MillimeterScale,
    offset: usize,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    scaled_coordinate(value, scale).map_err(|unscaled| {
        unscaled.charge(FramingError::structural(
            offset,
            format!("scaled {label} is invalid"),
        ))
    })
}

pub(crate) fn read_scaled_length(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    let offset = reader.position();
    let value = reader.f64()?;
    scaled_framing_coordinate(value, scale, offset, label)
}

pub(crate) fn scaled_point(
    value: [f64; 3],
    scale: MillimeterScale,
) -> Result<FinitePoint3, Unscaled> {
    FinitePoint3::new(cadmpeg_ir::math::Point3::new(
        value[0] * scale.value(),
        value[1] * scale.value(),
        value[2] * scale.value(),
    ))
    .ok_or(if value.iter().all(|value| value.is_finite()) {
        Unscaled::Overflow
    } else {
        Unscaled::NonFinite
    })
}

#[cfg(test)]
pub(crate) mod tests;
