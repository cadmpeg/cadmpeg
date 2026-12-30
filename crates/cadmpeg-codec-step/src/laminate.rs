// SPDX-License-Identifier: Apache-2.0
//! AP242 composite laminate stack data model, validation properties, E4
//! point/line/area composite instructions, and pure edit/validation helpers
//! (`#5564`).
//!
//! Keeps composite layup structure strictly separate from assembly product
//! definitions and occurrences:
//! - A composite panel remains a single product definition with its assembly
//!   occurrences (plus any real mechanical part such as a fastener named
//!   `"ply"`).
//! - Plies, processed cores, ply pieces, laminate tables, layup sequences, and
//!   drop-off zones live inside [`StepLaminateRecord`] and never inflate
//!   assembly component counts.
//! - Local material orientation frames are stored independently from assembly
//!   occurrence transforms and signed ply orientation angles.
//! - AP242 E4 point (`point_zone_given_by_point` / `core_sample`), line
//!   (`guide_curve`), and area (`fibre_orientation_tolerance_region`)
//!   composite instructions carry distinct specification IDs, shapes,
//!   assignments, scopes, revisions, and measured extents, and transform cleanly
//!   into fixed assembly coordinates under rotated panel occurrences.
//! - Deleting a ply never reassigns or widens its instructions to an
//!   overlapping ply or the whole panel; unresolved instructions are reported
//!   explicitly.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

cadmpeg_core::named_optional_field!(deserialize_material_ref, String, "material_ref");
cadmpeg_core::named_optional_field!(
    deserialize_orientation_frame_id,
    String,
    "orientation_frame_id"
);
cadmpeg_core::named_optional_field!(deserialize_stock_ref, String, "stock_ref");
cadmpeg_core::named_optional_field!(deserialize_boundary_ref, String, "boundary_ref");
cadmpeg_core::named_optional_field!(
    deserialize_support_surface_ref,
    String,
    "support_surface_ref"
);
cadmpeg_core::named_optional_field!(deserialize_notes, String, "notes");
cadmpeg_core::named_optional_field!(deserialize_occurrence_id, String, "occurrence_id");
cadmpeg_core::named_optional_field!(deserialize_target_ply_id, String, "target_ply_id");
cadmpeg_core::named_optional_field!(deserialize_target_zone_id, String, "target_zone_id");
cadmpeg_core::named_optional_field!(
    deserialize_local_frame,
    StepLaminateLocalFrame,
    "local_frame"
);
cadmpeg_core::named_optional_field!(
    deserialize_validation_properties,
    StepLaminateValidationProperties,
    "validation_properties"
);
cadmpeg_core::named_optional_field!(deserialize_density_kg_m3, f64, "density_kg_m3");
cadmpeg_core::named_optional_field!(deserialize_cell_size_mm, f64, "cell_size_mm");
cadmpeg_core::named_optional_field!(deserialize_applied_area_mm2, f64, "applied_area_mm2");
cadmpeg_core::named_optional_field!(deserialize_material_usage_kg, f64, "material_usage_kg");
cadmpeg_core::named_optional_field!(deserialize_total_thickness_mm, f64, "total_thickness_mm");
cadmpeg_core::named_optional_field!(
    deserialize_nominal_thickness_mm,
    f64,
    "nominal_thickness_mm"
);
cadmpeg_core::named_optional_field!(deserialize_ply_count, usize, "ply_count");
cadmpeg_core::named_optional_field!(deserialize_core_count, usize, "core_count");
cadmpeg_core::named_optional_field!(deserialize_ply_piece_count, usize, "ply_piece_count");
cadmpeg_core::named_optional_field!(deserialize_declared_edition, String, "declared_edition");
cadmpeg_core::named_optional_field!(deserialize_source_revision, String, "source_revision");

fn sanitize_key(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "document".to_owned()
    } else {
        cleaned
    }
}

/// Stable identity for a laminate record scoped to `scope`.
pub(crate) fn laminate_identity(scope: &str) -> Identity {
    ids::data(
        kind!("laminate"),
        IdentityKey::encode_segment(&sanitize_key(scope)),
    )
}

/// Returns the 4x4 row-major identity transform matrix.
#[must_use]
pub(crate) const fn mat4_identity() -> [f64; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Returns a 4x4 row-major rigid transform translating by `(x, y, z)` mm and
/// rotating by `angle_deg` degrees about `+Z`.
#[cfg(test)]
#[must_use]
pub(crate) fn mat4_translate_rot_z(x: f64, y: f64, z: f64, angle_deg: f64) -> [f64; 16] {
    let rad = angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    [
        cos_a, -sin_a, 0.0, x, //
        sin_a, cos_a, 0.0, y, //
        0.0, 0.0, 1.0, z, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Transforms a 3D point in panel/ply local coordinates (mm) by a 4x4 row-major
/// homogeneous rigid transform matrix into fixed assembly coordinates (mm).
#[cfg(test)]
#[must_use]
pub(crate) fn transform_point(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11],
    ]
}

/// Local material orientation reference frame for a composite laminate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateLocalFrame {
    /// Logical frame ID (e.g. `"MAT_FRAME_0"`).
    pub(crate) frame_id: String,
    /// Frame origin in panel coordinates (mm).
    pub(crate) origin_mm: [f64; 3],
    /// Material 0-degree reference axis (unit vector).
    pub(crate) ref_axis: [f64; 3],
    /// Stacking normal direction (unit vector).
    pub(crate) stack_direction: [f64; 3],
}

const FRAME_AXIS_LEN_SQ_MIN: f64 = 1.0e-12;
const THICKNESS_TOL_MM: f64 = 1.0e-6;
const AREA_TOL_MM2: f64 = 1.0e-4;
const MASS_TOL_KG: f64 = 1.0e-6;
#[cfg(test)]
const EXTENT_TOL: f64 = 1.0e-9;

impl StepLaminateLocalFrame {
    #[must_use]
    pub(crate) fn is_valid(&self) -> bool {
        let all_finite = self.origin_mm.iter().all(|v| v.is_finite())
            && self.ref_axis.iter().all(|v| v.is_finite())
            && self.stack_direction.iter().all(|v| v.is_finite());
        if !all_finite {
            return false;
        }
        let ref_len_sq = self.ref_axis[0] * self.ref_axis[0]
            + self.ref_axis[1] * self.ref_axis[1]
            + self.ref_axis[2] * self.ref_axis[2];
        let stack_len_sq = self.stack_direction[0] * self.stack_direction[0]
            + self.stack_direction[1] * self.stack_direction[1]
            + self.stack_direction[2] * self.stack_direction[2];
        !self.frame_id.trim().is_empty()
            && ref_len_sq > FRAME_AXIS_LEN_SQ_MIN
            && stack_len_sq > FRAME_AXIS_LEN_SQ_MIN
    }
}

/// One composite ply constituent inside a laminate stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminatePly {
    /// Logical ply ID (e.g. `"PLY_1"`, `"Q"`, `"P"`).
    pub(crate) ply_id: String,
    /// Display name.
    pub(crate) name: String,
    /// Signed fibre orientation angle in degrees relative to the local material frame.
    pub(crate) orientation_deg: f64,
    /// Nominal cured ply thickness in millimetres.
    pub(crate) thickness_mm: f64,
    /// Optional material specification reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_ref"
    )]
    pub(crate) material_ref: Option<String>,
    /// Optional local material orientation frame ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_orientation_frame_id"
    )]
    pub(crate) orientation_frame_id: Option<String>,
    /// Optional stock material reference (`MAKE_FROM_USAGE_OPTION`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stock_ref"
    )]
    pub(crate) stock_ref: Option<String>,
    /// Optional boundary curve/loop reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary_ref"
    )]
    pub(crate) boundary_ref: Option<String>,
    /// Optional support surface reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_support_surface_ref"
    )]
    pub(crate) support_surface_ref: Option<String>,
    /// Optional applied area in square millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_applied_area_mm2"
    )]
    pub(crate) applied_area_mm2: Option<f64>,
    /// Optional material usage mass in kilograms.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_usage_kg"
    )]
    pub(crate) material_usage_kg: Option<f64>,
}

/// One ordered layer (`PLY_LAMINATE_SEQUENCE_DEFINITION` or
/// `COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION`) in a laminate stack.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepLaminateSequence {
    /// Logical sequence/layer ID (e.g. `"SEQ_1"`).
    pub(crate) sequence_id: String,
    /// Zero-based canonical position in the layup order.
    pub(crate) order_index: usize,
    /// Ordered constituent ply or core IDs belonging to this sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) constituent_ids: Vec<String>,
}

/// Processed core constituent (`processed_core`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateCore {
    /// Logical core ID.
    pub(crate) core_id: String,
    /// Display name.
    pub(crate) name: String,
    /// Nominal core thickness in millimetres.
    pub(crate) thickness_mm: f64,
    /// Optional core material specification reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_ref"
    )]
    pub(crate) material_ref: Option<String>,
    /// Optional density in kg/m³.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_density_kg_m3"
    )]
    pub(crate) density_kg_m3: Option<f64>,
    /// Optional honeycomb cell size in millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cell_size_mm"
    )]
    pub(crate) cell_size_mm: Option<f64>,
    /// Optional applied area in square millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_applied_area_mm2"
    )]
    pub(crate) applied_area_mm2: Option<f64>,
    /// Optional material usage mass in kilograms.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_usage_kg"
    )]
    pub(crate) material_usage_kg: Option<f64>,
}

/// Ply piece child of a ply (`NEXT_ASSEMBLY_USAGE_OCCURRENCE` from ply to piece).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminatePlyPiece {
    /// Logical ply piece ID.
    pub(crate) piece_id: String,
    /// Parent ply ID.
    pub(crate) parent_ply_id: String,
    /// Optional boundary curve/loop reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary_ref"
    )]
    pub(crate) boundary_ref: Option<String>,
    /// Optional applied area in square millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_applied_area_mm2"
    )]
    pub(crate) applied_area_mm2: Option<f64>,
    /// Optional material usage mass in kilograms.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_usage_kg"
    )]
    pub(crate) material_usage_kg: Option<f64>,
}

/// Laminate drop-off zone (`ZONE_STRUCTURAL_MAKEUP` / `THICKNESS_LAMINATE_TABLE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateZone {
    /// Logical zone ID.
    pub(crate) zone_id: String,
    /// Display name.
    pub(crate) name: String,
    /// Active constituent ply IDs present in this zone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) active_ply_ids: Vec<String>,
    /// Constituent ply IDs explicitly dropped in this zone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) dropped_ply_ids: Vec<String>,
    /// Stacking direction vector in panel coordinates.
    pub(crate) stack_direction: [f64; 3],
    /// Optional boundary curve/loop reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary_ref"
    )]
    pub(crate) boundary_ref: Option<String>,
    /// Optional material specification reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_ref"
    )]
    pub(crate) material_ref: Option<String>,
    /// Optional support surface reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_support_surface_ref"
    )]
    pub(crate) support_surface_ref: Option<String>,
    /// Optional declared nominal zone thickness in millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nominal_thickness_mm"
    )]
    pub(crate) nominal_thickness_mm: Option<f64>,
}

/// Composite material validation properties (CAx-IF / MBx-IF Recommended Practices).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct StepLaminateValidationProperties {
    /// Declared total nominal laminate thickness in millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_total_thickness_mm"
    )]
    pub(crate) total_thickness_mm: Option<f64>,
    /// Declared ply count.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ply_count"
    )]
    pub(crate) ply_count: Option<usize>,
    /// Declared processed core count.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_core_count"
    )]
    pub(crate) core_count: Option<usize>,
    /// Declared ply piece count.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ply_piece_count"
    )]
    pub(crate) ply_piece_count: Option<usize>,
    /// Declared total applied area in square millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_applied_area_mm2"
    )]
    pub(crate) applied_area_mm2: Option<f64>,
    /// Declared total material usage mass in kilograms.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_usage_kg"
    )]
    pub(crate) material_usage_kg: Option<f64>,
    /// Optional declared schema edition label.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_declared_edition"
    )]
    pub(crate) declared_edition: Option<String>,
}

/// Placement occurrence of the composite panel in the assembly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateOccurrence {
    /// Logical occurrence ID (e.g. `"PANEL_OCC_1"`, `"PANEL_OCC_2"`).
    pub(crate) occurrence_id: String,
    /// Referenced panel definition ID.
    pub(crate) panel_id: String,
    /// 4x4 row-major rigid placement transform in fixed assembly coordinates (mm).
    pub(crate) transform: [f64; 16],
}

/// AP242 E4 composite instruction kind distinguishing point, line, and area specs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepLaminateInstructionKind {
    /// Point-based specification (`point_zone_given_by_point` / `core_sample`).
    Point,
    /// Line-based specification (`guide_curve`).
    Line,
    /// Area-based specification (`fibre_orientation_tolerance_region`).
    Area,
}

impl StepLaminateInstructionKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Line => "line",
            Self::Area => "area",
        }
    }

    pub(crate) const fn default_step_entity(self) -> &'static str {
        match self {
            Self::Point => "POINT_ZONE_GIVEN_BY_POINT",
            Self::Line => "GUIDE_CURVE",
            Self::Area => "FIBRE_ORIENTATION_TOLERANCE_REGION",
        }
    }

    pub(crate) fn from_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "point" | "point_zone_given_by_point" | "core_sample" => Some(Self::Point),
            "line" | "guide_curve" => Some(Self::Line),
            "area" | "fibre_orientation_tolerance_region" => Some(Self::Area),
            _ => None,
        }
    }
}

/// Permitted target scope of an E4 composite instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepLaminateInstructionScope {
    Ply,
    Zone,
    Panel,
}

impl StepLaminateInstructionScope {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Ply => "ply",
            Self::Zone => "zone",
            Self::Panel => "panel",
        }
    }

    pub(crate) fn from_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ply" => Some(Self::Ply),
            "zone" => Some(Self::Zone),
            "panel" => Some(Self::Panel),
            _ => None,
        }
    }
}

/// Geometry of a point, line, or area E4 composite instruction in the target
/// ply's local plane (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub(crate) enum StepLaminateInstructionGeometry {
    Point {
        coords_mm: [f64; 3],
    },
    Line {
        start_mm: [f64; 3],
        end_mm: [f64; 3],
    },
    Area {
        origin_mm: [f64; 3],
        width_mm: f64,
        height_mm: f64,
        area_mm2: f64,
    },
}

impl StepLaminateInstructionGeometry {
    /// Returns the measured extent (`0.0` for point, Euclidean length in mm for
    /// line, covered area in mm² for area).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn measured_extent(&self) -> f64 {
        match self {
            Self::Point { .. } => 0.0,
            Self::Line { start_mm, end_mm } => {
                let dx = end_mm[0] - start_mm[0];
                let dy = end_mm[1] - start_mm[1];
                let dz = end_mm[2] - start_mm[2];
                (dx * dx + dy * dy + dz * dz).sqrt()
            }
            Self::Area { area_mm2, .. } => *area_mm2,
        }
    }
}

/// One AP242 E4 point, line, or area composite specification instruction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateInstruction {
    /// Separate specification ID.
    pub(crate) instruction_id: String,
    /// Point, line, or area instruction kind.
    pub(crate) kind: StepLaminateInstructionKind,
    /// Part 21 MIM entity name (e.g. `"POINT_ZONE_GIVEN_BY_POINT"`).
    pub(crate) step_entity: String,
    /// Permitted scope (`ply`, `zone`, or `panel`).
    pub(crate) scope: StepLaminateInstructionScope,
    /// Target ply ID when assigned to a ply (e.g. `"Q"`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_ply_id"
    )]
    pub(crate) target_ply_id: Option<String>,
    /// Target zone ID when assigned to a zone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_zone_id"
    )]
    pub(crate) target_zone_id: Option<String>,
    /// Optional panel occurrence ID (e.g. `"PANEL_OCC_2"`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_id"
    )]
    pub(crate) occurrence_id: Option<String>,
    /// Specification revision string.
    pub(crate) revision: String,
    /// Local geometry in the target ply/panel plane (mm).
    pub(crate) geometry: StepLaminateInstructionGeometry,
    /// Optional specification parameters (e.g. tolerance angle, sample depth).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) parameters: BTreeMap<String, String>,
    /// Whether this instruction came from a native AP242 E4 Part 21 entity
    /// rather than round-trip metadata.
    #[serde(default)]
    pub(crate) from_native_e4_entity: bool,
}

/// Transformed instruction geometry in fixed assembly coordinates (mm).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TransformedInstructionExtent {
    Point {
        assembly_mm: [f64; 3],
    },
    Line {
        start_mm: [f64; 3],
        end_mm: [f64; 3],
        length_mm: f64,
    },
    Area {
        origin_mm: [f64; 3],
        u_corner_mm: [f64; 3],
        v_corner_mm: [f64; 3],
        area_mm2: f64,
    },
}

/// Outcome of comparing one composite instruction field independently.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldMatch {
    Equal,
    Different,
}

#[cfg(test)]
impl FieldMatch {
    const fn from_bool(equal: bool) -> Self {
        if equal {
            Self::Equal
        } else {
            Self::Different
        }
    }

    pub(crate) const fn is_equal(self) -> bool {
        matches!(self, Self::Equal)
    }
}

/// Independent field-by-field comparison between two composite instructions.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StepLaminateInstructionComparison {
    pub(crate) shape: FieldMatch,
    pub(crate) assignment: FieldMatch,
    pub(crate) scope: FieldMatch,
    pub(crate) revision: FieldMatch,
    pub(crate) measured_extent: FieldMatch,
}

/// Structured diagnostic naming the exact affected laminate layer, ply, zone,
/// occurrence, or instruction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepLaminateDiagnostic {
    /// Stable `laminate.*` code.
    pub(crate) code: String,
    /// Exact affected object (e.g. `"layer:SEQ_2"`, `"ply:Q"`, `"instruction:INST_1"`).
    pub(crate) affected_object: String,
    /// Human-readable description of the issue.
    pub(crate) message: String,
}

/// Canonical STEP-native record for a composite laminate panel definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepLaminateRecord {
    /// Stable record identity (`step:data:laminate#<scope>`).
    pub(crate) id: Identity,
    /// Logical document/panel scope.
    pub(crate) scope: String,
    /// Composite panel product definition ID.
    pub(crate) panel_id: String,
    /// Display name of the composite panel.
    pub(crate) panel_name: String,
    /// Optional source revision string.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_revision"
    )]
    pub(crate) source_revision: Option<String>,
    /// Declared local material orientation frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_local_frame"
    )]
    pub(crate) local_frame: Option<StepLaminateLocalFrame>,
    /// Ordered layup sequence definitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sequences: Vec<StepLaminateSequence>,
    /// Constituent plies in the laminate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) plies: Vec<StepLaminatePly>,
    /// Processed cores in the laminate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) cores: Vec<StepLaminateCore>,
    /// Ply pieces belonging to plies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) ply_pieces: Vec<StepLaminatePlyPiece>,
    /// Drop-off / structural makeup zones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) zones: Vec<StepLaminateZone>,
    /// Panel placement occurrences in the assembly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) occurrences: Vec<StepLaminateOccurrence>,
    /// AP242 E4 point/line/area composite instructions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) instructions: Vec<StepLaminateInstruction>,
    /// Declared validation properties.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_validation_properties"
    )]
    pub(crate) validation_properties: Option<StepLaminateValidationProperties>,
    /// Validation and schema-edition diagnostics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepLaminateDiagnostic>,
}

impl StepLaminateRecord {
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.sequences.is_empty()
            && self.plies.is_empty()
            && self.cores.is_empty()
            && self.ply_pieces.is_empty()
            && self.zones.is_empty()
            && self.instructions.is_empty()
            && self.validation_properties.is_none()
    }
}

/// Canonicalizes all collections so reordering source Part 21 records has no
/// effect on the stored laminate representation.
pub(crate) fn canonicalize_record(record: &mut StepLaminateRecord) {
    record.sequences.sort_by(|a, b| {
        a.order_index
            .cmp(&b.order_index)
            .then_with(|| a.sequence_id.cmp(&b.sequence_id))
    });
    for seq in &mut record.sequences {
        seq.constituent_ids.sort();
    }
    record
        .plies
        .sort_by(|a, b| a.ply_id.cmp(&b.ply_id).then_with(|| a.name.cmp(&b.name)));
    record
        .cores
        .sort_by(|a, b| a.core_id.cmp(&b.core_id).then_with(|| a.name.cmp(&b.name)));
    record.ply_pieces.sort_by(|a, b| {
        a.parent_ply_id
            .cmp(&b.parent_ply_id)
            .then_with(|| a.piece_id.cmp(&b.piece_id))
    });
    for zone in &mut record.zones {
        zone.active_ply_ids.sort();
        zone.dropped_ply_ids.sort();
    }
    record
        .zones
        .sort_by(|a, b| a.zone_id.cmp(&b.zone_id).then_with(|| a.name.cmp(&b.name)));
    record.occurrences.sort_by(|a, b| {
        a.occurrence_id
            .cmp(&b.occurrence_id)
            .then_with(|| a.panel_id.cmp(&b.panel_id))
    });
    record.instructions.sort_by(|a, b| {
        a.instruction_id
            .cmp(&b.instruction_id)
            .then_with(|| a.kind.cmp(&b.kind))
    });
    record.diagnostics.sort();
    record.diagnostics.dedup();
}

/// Computes total nominal thickness in millimetres from all ordered sequences
/// (plies and processed cores).
#[must_use]
pub(crate) fn compute_nominal_thickness_mm(record: &StepLaminateRecord) -> f64 {
    let ply_map: BTreeMap<&str, &StepLaminatePly> = record
        .plies
        .iter()
        .map(|ply| (ply.ply_id.as_str(), ply))
        .collect();
    let core_map: BTreeMap<&str, &StepLaminateCore> = record
        .cores
        .iter()
        .map(|core| (core.core_id.as_str(), core))
        .collect();
    let mut total = 0.0_f64;
    if record.sequences.is_empty() {
        for ply in &record.plies {
            total += ply.thickness_mm;
        }
        for core in &record.cores {
            total += core.thickness_mm;
        }
        return total;
    }
    for seq in &record.sequences {
        for id in &seq.constituent_ids {
            if let Some(ply) = ply_map.get(id.as_str()) {
                total += ply.thickness_mm;
            } else if let Some(core) = core_map.get(id.as_str()) {
                total += core.thickness_mm;
            }
        }
    }
    total
}

/// Computes the nominal thickness of a specific drop-off zone (mm).
#[must_use]
pub(crate) fn compute_zone_thickness_mm(
    record: &StepLaminateRecord,
    zone: &StepLaminateZone,
) -> f64 {
    let ply_map: BTreeMap<&str, &StepLaminatePly> = record
        .plies
        .iter()
        .map(|ply| (ply.ply_id.as_str(), ply))
        .collect();
    let dropped: BTreeSet<&str> = zone.dropped_ply_ids.iter().map(String::as_str).collect();
    if !zone.active_ply_ids.is_empty() {
        return zone
            .active_ply_ids
            .iter()
            .filter(|id| !dropped.contains(id.as_str()))
            .filter_map(|id| ply_map.get(id.as_str()))
            .map(|ply| ply.thickness_mm)
            .sum();
    }
    record
        .plies
        .iter()
        .filter(|ply| !dropped.contains(ply.ply_id.as_str()))
        .map(|ply| ply.thickness_mm)
        .sum()
}

/// Computes validation properties directly from the structured laminate record.
#[must_use]
pub(crate) fn compute_validation_properties(
    record: &StepLaminateRecord,
) -> StepLaminateValidationProperties {
    let total_thickness_mm = compute_nominal_thickness_mm(record);
    let mut applied_area_sum = 0.0_f64;
    let mut has_area = false;
    let mut material_usage_sum = 0.0_f64;
    let mut has_usage = false;

    for ply in &record.plies {
        if let Some(area) = ply.applied_area_mm2 {
            applied_area_sum += area;
            has_area = true;
        }
        if let Some(usage) = ply.material_usage_kg {
            material_usage_sum += usage;
            has_usage = true;
        }
    }
    for core in &record.cores {
        if let Some(area) = core.applied_area_mm2 {
            applied_area_sum += area;
            has_area = true;
        }
        if let Some(usage) = core.material_usage_kg {
            material_usage_sum += usage;
            has_usage = true;
        }
    }

    StepLaminateValidationProperties {
        total_thickness_mm: Some(total_thickness_mm),
        ply_count: Some(record.plies.len()),
        core_count: Some(record.cores.len()),
        ply_piece_count: Some(record.ply_pieces.len()),
        applied_area_mm2: has_area.then_some(applied_area_sum),
        material_usage_kg: has_usage.then_some(material_usage_sum),
        declared_edition: record
            .validation_properties
            .as_ref()
            .and_then(|vp| vp.declared_edition.clone()),
    }
}

/// Returns the signed orientation sequence in canonical layer order.
#[cfg(test)]
#[must_use]
pub(crate) fn signed_orientation_sequence(record: &StepLaminateRecord) -> Vec<f64> {
    let ply_map: BTreeMap<&str, &StepLaminatePly> = record
        .plies
        .iter()
        .map(|ply| (ply.ply_id.as_str(), ply))
        .collect();
    let mut seqs = record.sequences.clone();
    seqs.sort_by_key(|seq| seq.order_index);
    let mut angles = Vec::new();
    for seq in seqs {
        for id in seq.constituent_ids {
            if let Some(ply) = ply_map.get(id.as_str()) {
                angles.push(ply.orientation_deg);
            }
        }
    }
    angles
}

/// Swaps the two middle sequence entries (`index_a` and `index_b`) while
/// preserving total nominal thickness and the local material orientation frame.
#[cfg(test)]
pub(crate) fn swap_sequence_positions(
    record: &mut StepLaminateRecord,
    index_a: usize,
    index_b: usize,
) -> Result<(), CodecError> {
    let pos_a = record
        .sequences
        .iter()
        .position(|s| s.order_index == index_a)
        .ok_or_else(|| CodecError::InvalidInput(format!("sequence index {index_a} not found")))?;
    let pos_b = record
        .sequences
        .iter()
        .position(|s| s.order_index == index_b)
        .ok_or_else(|| CodecError::InvalidInput(format!("sequence index {index_b} not found")))?;
    record.sequences[pos_a].order_index = index_b;
    record.sequences[pos_b].order_index = index_a;
    canonicalize_record(record);
    Ok(())
}

/// Deletes `ply_id` from the laminate stack without touching any overlapping
/// ply or widening/reassigning any instruction targeting `ply_id`.
#[cfg(test)]
pub(crate) fn delete_ply(record: &mut StepLaminateRecord, ply_id: &str) -> Result<(), CodecError> {
    let before = record.plies.len();
    record.plies.retain(|ply| ply.ply_id != ply_id);
    if record.plies.len() == before {
        return Err(CodecError::InvalidInput(format!(
            "ply '{ply_id}' not found"
        )));
    }
    for seq in &mut record.sequences {
        seq.constituent_ids.retain(|id| id != ply_id);
    }
    record
        .ply_pieces
        .retain(|piece| piece.parent_ply_id != ply_id);
    canonicalize_record(record);
    Ok(())
}

/// Transforms an E4 point, line, or area instruction from the target ply/panel
/// plane into fixed assembly coordinates using `occurrence_transform`.
#[cfg(test)]
#[must_use]
pub(crate) fn transform_instruction_to_assembly(
    instruction: &StepLaminateInstruction,
    occurrence_transform: &[f64; 16],
) -> TransformedInstructionExtent {
    match &instruction.geometry {
        StepLaminateInstructionGeometry::Point { coords_mm } => {
            TransformedInstructionExtent::Point {
                assembly_mm: transform_point(occurrence_transform, *coords_mm),
            }
        }
        StepLaminateInstructionGeometry::Line { start_mm, end_mm } => {
            let start = transform_point(occurrence_transform, *start_mm);
            let end = transform_point(occurrence_transform, *end_mm);
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let dz = end[2] - start[2];
            TransformedInstructionExtent::Line {
                start_mm: start,
                end_mm: end,
                length_mm: (dx * dx + dy * dy + dz * dz).sqrt(),
            }
        }
        StepLaminateInstructionGeometry::Area {
            origin_mm,
            width_mm,
            height_mm,
            ..
        } => {
            let o = transform_point(occurrence_transform, *origin_mm);
            let u = transform_point(
                occurrence_transform,
                [origin_mm[0] + width_mm, origin_mm[1], origin_mm[2]],
            );
            let v = transform_point(
                occurrence_transform,
                [origin_mm[0], origin_mm[1] + height_mm, origin_mm[2]],
            );
            let ux = u[0] - o[0];
            let uy = u[1] - o[1];
            let uz = u[2] - o[2];
            let vx = v[0] - o[0];
            let vy = v[1] - o[1];
            let vz = v[2] - o[2];
            let cx = uy * vz - uz * vy;
            let cy = uz * vx - ux * vz;
            let cz = ux * vy - uy * vx;
            let area_mm2 = (cx * cx + cy * cy + cz * cz).sqrt();
            TransformedInstructionExtent::Area {
                origin_mm: o,
                u_corner_mm: u,
                v_corner_mm: v,
                area_mm2,
            }
        }
    }
}

/// Compares two instructions independently across shape, assignment, scope,
/// revision, and measured extent.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_instructions(
    a: &StepLaminateInstruction,
    b: &StepLaminateInstruction,
) -> StepLaminateInstructionComparison {
    let shape_equal =
        a.kind == b.kind && a.step_entity == b.step_entity && a.geometry == b.geometry;
    let assignment_equal = a.target_ply_id == b.target_ply_id
        && a.target_zone_id == b.target_zone_id
        && a.occurrence_id == b.occurrence_id;
    let scope_equal = a.scope == b.scope;
    let revision_equal = a.revision == b.revision;
    let measured_extent_equal =
        (a.geometry.measured_extent() - b.geometry.measured_extent()).abs() <= EXTENT_TOL;
    StepLaminateInstructionComparison {
        shape: FieldMatch::from_bool(shape_equal),
        assignment: FieldMatch::from_bool(assignment_equal),
        scope: FieldMatch::from_bool(scope_equal),
        revision: FieldMatch::from_bool(revision_equal),
        measured_extent: FieldMatch::from_bool(measured_extent_equal),
    }
}

/// Validates a laminate record and emits structured diagnostics naming the
/// exact affected layer, ply, zone, occurrence, or instruction.
pub(crate) fn validate_laminate(record: &StepLaminateRecord) -> Vec<StepLaminateDiagnostic> {
    let mut diagnostics = Vec::new();
    let frame_id_opt = record
        .local_frame
        .as_ref()
        .filter(|f| f.is_valid())
        .map(|f| f.frame_id.as_str());

    let ply_ids: BTreeSet<&str> = record.plies.iter().map(|p| p.ply_id.as_str()).collect();
    let zone_ids: BTreeSet<&str> = record.zones.iter().map(|z| z.zone_id.as_str()).collect();
    let occ_ids: BTreeSet<&str> = record
        .occurrences
        .iter()
        .map(|o| o.occurrence_id.as_str())
        .collect();

    for ply in &record.plies {
        if ply
            .material_ref
            .as_deref()
            .is_none_or(|m| m.trim().is_empty())
        {
            diagnostics.push(StepLaminateDiagnostic {
                code: "laminate.missing-material".to_owned(),
                affected_object: format!("ply:{}", ply.ply_id),
                message: format!(
                    "ply '{}' ({}) is missing its material specification",
                    ply.ply_id, ply.name
                ),
            });
        }
        let has_frame = match ply.orientation_frame_id.as_deref() {
            Some(fid) if !fid.trim().is_empty() => frame_id_opt == Some(fid),
            _ => false,
        };
        if !has_frame {
            diagnostics.push(StepLaminateDiagnostic {
                code: "laminate.missing-frame".to_owned(),
                affected_object: format!("ply:{}", ply.ply_id),
                message: format!(
                    "ply '{}' ({}) is missing a valid local material orientation frame",
                    ply.ply_id, ply.name
                ),
            });
        }
    }

    for zone in &record.zones {
        if let Some(declared) = zone.nominal_thickness_mm {
            let computed = compute_zone_thickness_mm(record, zone);
            if !declared.is_finite() || (declared - computed).abs() > THICKNESS_TOL_MM {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("zone:{}", zone.zone_id),
                    message: format!(
                        "zone '{}' declared nominal thickness {declared} mm does not match computed {computed} mm",
                        zone.zone_id
                    ),
                });
            }
        }
    }

    if let Some(vp) = &record.validation_properties {
        let computed = compute_validation_properties(record);
        if let (Some(decl), Some(comp)) = (vp.total_thickness_mm, computed.total_thickness_mm) {
            if !decl.is_finite() || (decl - comp).abs() > THICKNESS_TOL_MM {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!(
                        "declared total thickness {decl} mm does not match computed {comp} mm"
                    ),
                });
            }
        }
        if let (Some(decl), Some(comp)) = (vp.ply_count, computed.ply_count) {
            if decl != comp {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!("declared ply count {decl} does not match actual {comp}"),
                });
            }
        }
        if let (Some(decl), Some(comp)) = (vp.core_count, computed.core_count) {
            if decl != comp {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!("declared core count {decl} does not match actual {comp}"),
                });
            }
        }
        if let (Some(decl), Some(comp)) = (vp.ply_piece_count, computed.ply_piece_count) {
            if decl != comp {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!(
                        "declared ply piece count {decl} does not match actual {comp}"
                    ),
                });
            }
        }
        if let (Some(decl), Some(comp)) = (vp.applied_area_mm2, computed.applied_area_mm2) {
            if !decl.is_finite() || (decl - comp).abs() > AREA_TOL_MM2 {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!(
                        "declared applied area {decl} mm2 does not match computed {comp} mm2"
                    ),
                });
            }
        }
        if let (Some(decl), Some(comp)) = (vp.material_usage_kg, computed.material_usage_kg) {
            if !decl.is_finite() || (decl - comp).abs() > MASS_TOL_KG {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.validation-mismatch".to_owned(),
                    affected_object: format!("panel:{}", record.panel_id),
                    message: format!(
                        "declared material usage {decl} kg does not match computed {comp} kg"
                    ),
                });
            }
        }
    }

    let mut seen_inst_ids = BTreeSet::new();
    for inst in &record.instructions {
        if !seen_inst_ids.insert(inst.instruction_id.as_str()) {
            diagnostics.push(StepLaminateDiagnostic {
                code: "laminate.unresolved-instruction".to_owned(),
                affected_object: format!("instruction:{}", inst.instruction_id),
                message: format!(
                    "duplicate composite instruction specification ID '{}'",
                    inst.instruction_id
                ),
            });
        }
        if inst.scope == StepLaminateInstructionScope::Ply {
            match inst.target_ply_id.as_deref() {
                Some(ply_id) if ply_ids.contains(ply_id) => {}
                Some(ply_id) => {
                    diagnostics.push(StepLaminateDiagnostic {
                        code: "laminate.unresolved-instruction".to_owned(),
                        affected_object: format!("instruction:{}", inst.instruction_id),
                        message: format!(
                            "instruction '{}' targets missing ply '{ply_id}'; refusing to reassign or widen to overlapping plies or panel",
                            inst.instruction_id
                        ),
                    });
                }
                None => {
                    diagnostics.push(StepLaminateDiagnostic {
                        code: "laminate.unresolved-instruction".to_owned(),
                        affected_object: format!("instruction:{}", inst.instruction_id),
                        message: format!(
                            "ply-scoped instruction '{}' specifies no target ply",
                            inst.instruction_id
                        ),
                    });
                }
            }
        } else if inst.scope == StepLaminateInstructionScope::Zone {
            match inst.target_zone_id.as_deref() {
                Some(zone_id) if zone_ids.contains(zone_id) => {}
                Some(zone_id) => {
                    diagnostics.push(StepLaminateDiagnostic {
                        code: "laminate.unresolved-instruction".to_owned(),
                        affected_object: format!("instruction:{}", inst.instruction_id),
                        message: format!(
                            "instruction '{}' targets missing zone '{zone_id}'; refusing to widen to panel",
                            inst.instruction_id
                        ),
                    });
                }
                None => {
                    diagnostics.push(StepLaminateDiagnostic {
                        code: "laminate.unresolved-instruction".to_owned(),
                        affected_object: format!("instruction:{}", inst.instruction_id),
                        message: format!(
                            "zone-scoped instruction '{}' specifies no target zone",
                            inst.instruction_id
                        ),
                    });
                }
            }
        }

        if let Some(occ_id) = inst.occurrence_id.as_deref() {
            if !occ_ids.contains(occ_id) {
                diagnostics.push(StepLaminateDiagnostic {
                    code: "laminate.unsupported-placement".to_owned(),
                    affected_object: format!("instruction:{}", inst.instruction_id),
                    message: format!(
                        "instruction '{}' references unsupported or missing occurrence '{occ_id}'; refusing to widen to whole panel",
                        inst.instruction_id
                    ),
                });
            }
        }
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}
