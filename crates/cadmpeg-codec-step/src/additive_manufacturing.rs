// SPDX-License-Identifier: Apache-2.0
//! AP242 additive manufacturing build layout data model, inventory/BOM
//! separation, and pure edit/validation helpers (`#5574`).
//!
//! Keeps every concern of an additive build layout strictly separate from the
//! delivered product assembly:
//! - Design product definitions carry their original `design_link`,
//!   `source_revision`, nominal bounding dimensions, and **distinct**
//!   `exact_shape_ref` vs `tessellated_shape_ref` carriers.
//! - Build platforms and support structures are explicitly typed as
//!   [`StepAdditiveResourceRole::ProcessResource`] and can **never** enter
//!   [`downstream_bom`] as purchased/delivered components.
//! - Build placements carry their build-space transform, explicit build
//!   orientation, referenced product ID, optional platform ID, and
//!   `source_revision`.
//! - Process metadata (process type, layer thickness, material/powder spec,
//!   notes) is stored separately from design links and shape representations.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

#[cfg(test)]
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

cadmpeg_core::named_optional_field!(deserialize_format_note, String, "format_note");
cadmpeg_core::named_optional_field!(
    deserialize_exact_shape_ref,
    StepAdditiveShapeRef,
    "exact_shape_ref"
);
cadmpeg_core::named_optional_field!(
    deserialize_tessellated_shape_ref,
    StepAdditiveShapeRef,
    "tessellated_shape_ref"
);
cadmpeg_core::named_optional_field!(deserialize_material_spec, String, "material_spec");
cadmpeg_core::named_optional_field!(deserialize_surface_finish, String, "surface_finish");
cadmpeg_core::named_optional_field!(deserialize_platform_id, String, "platform_id");
cadmpeg_core::named_optional_field!(deserialize_notes, String, "notes");
cadmpeg_core::named_optional_field!(deserialize_layer_thickness_mm, f64, "layer_thickness_mm");
cadmpeg_core::named_optional_field!(
    deserialize_process_metadata,
    StepAdditiveProcessMetadata,
    "process_metadata"
);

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

/// Stable identity for an additive manufacturing record scoped to `scope`.
pub(crate) fn additive_identity(scope: &str) -> Identity {
    ids::data(
        kind!("additive-manufacturing"),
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
/// rotating by `angle_deg` degrees about build `+Z`.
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

/// Explicit resource classification ensuring build plates and support
/// structures are never treated as delivered or purchased BOM products.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepAdditiveResourceRole {
    #[default]
    ProcessResource,
}

impl StepAdditiveResourceRole {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::ProcessResource => "process_resource",
        }
    }
}

/// Explicit carrier role preventing exact B-rep and tessellated shapes from
/// being conflated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepAdditiveShapeRole {
    ExactBrep,
    Tessellated,
}

impl StepAdditiveShapeRole {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::ExactBrep => "exact_brep",
            Self::Tessellated => "tessellated",
        }
    }

    pub(crate) fn from_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "exact_brep" | "exact" => Some(Self::ExactBrep),
            "tessellated" | "mesh" => Some(Self::Tessellated),
            _ => None,
        }
    }
}

/// Typed reference to either an exact B-rep shape or a tessellated shape.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepAdditiveShapeRef {
    /// Stable logical shape identifier.
    pub(crate) shape_id: String,
    /// Explicit carrier role (`exact_brep` vs `tessellated`).
    pub(crate) role: StepAdditiveShapeRole,
    /// Reference string pointing to the representation carrier.
    pub(crate) representation_ref: String,
    /// Optional format note (e.g. `"ADVANCED_BREP_SHAPE_REPRESENTATION"` or `"TESSELLATED_SHAPE_REPRESENTATION"`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_format_note"
    )]
    pub(crate) format_note: Option<String>,
}

/// Design product definition placed into an additive manufacturing build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAdditiveProductDefinition {
    /// Stable logical product definition ID.
    pub(crate) product_id: String,
    /// Display name / part number.
    pub(crate) name: String,
    /// Source revision identifier of the delivered design product.
    pub(crate) source_revision: String,
    /// Nominal bounding dimensions `[x, y, z]` in millimetres.
    pub(crate) nominal_dimensions_mm: [f64; 3],
    /// Link back to the originating design definition, separate from process metadata.
    pub(crate) design_link: String,
    /// Exact B-rep shape carrier, kept distinct from `tessellated_shape_ref`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_exact_shape_ref"
    )]
    pub(crate) exact_shape_ref: Option<StepAdditiveShapeRef>,
    /// Tessellated shape carrier, kept distinct from `exact_shape_ref`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tessellated_shape_ref"
    )]
    pub(crate) tessellated_shape_ref: Option<StepAdditiveShapeRef>,
}

/// Additive manufacturing build platform (`ProcessResource`, NOT a delivered product).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAdditiveBuildPlatform {
    /// Stable logical platform ID (e.g. `"PLATE_100X100"`).
    pub(crate) platform_id: String,
    /// Display name.
    pub(crate) name: String,
    /// Always `ProcessResource` — never counted in delivered product inventory or BOM.
    pub(crate) resource_role: StepAdditiveResourceRole,
    /// Nominal build plate extents `[x, y]` in millimetres.
    pub(crate) dimensions_mm: [f64; 2],
    /// 4x4 row-major placement frame in build coordinates (mm).
    pub(crate) placement: [f64; 16],
    /// Optional platform material specification.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_spec"
    )]
    pub(crate) material_spec: Option<String>,
    /// Optional surface finish note.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_surface_finish"
    )]
    pub(crate) surface_finish: Option<String>,
}

/// One build-space placement of a design product definition (e.g. `A`, `B`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAdditiveBuildPlacement {
    /// Stable logical placement ID (e.g. `"A"`, `"B"`).
    pub(crate) placement_id: String,
    /// Referenced [`StepAdditiveProductDefinition::product_id`].
    pub(crate) product_id: String,
    /// Optional referenced [`StepAdditiveBuildPlatform::platform_id`].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_platform_id"
    )]
    pub(crate) platform_id: Option<String>,
    /// 4x4 row-major transform in build coordinates (mm).
    pub(crate) transform: [f64; 16],
    /// Explicit build orientation angles `[rx, ry, rz]` in degrees.
    pub(crate) build_orientation_deg: [f64; 3],
    /// Source revision recorded for this build placement.
    pub(crate) source_revision: String,
}

/// Functional role of an additive manufacturing support structure.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepAdditiveSupportRole {
    Anchor,
    Thermal,
    Overhang,
    Lattice,
    Other(String),
}

impl StepAdditiveSupportRole {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Anchor => "anchor",
            Self::Thermal => "thermal",
            Self::Overhang => "overhang",
            Self::Lattice => "lattice",
            Self::Other(other) => other.as_str(),
        }
    }

    pub(crate) fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "anchor" => Self::Anchor,
            "thermal" => Self::Thermal,
            "overhang" => Self::Overhang,
            "lattice" => Self::Lattice,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// Support structure attached to a build placement (`ProcessResource`, NEVER a BOM item).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepAdditiveSupportRelationship {
    /// Stable logical support ID (e.g. `"S1"`).
    pub(crate) support_id: String,
    /// Always `ProcessResource` — never included in downstream BOM.
    pub(crate) resource_role: StepAdditiveResourceRole,
    /// Reference to the support structure geometry/shape.
    pub(crate) geometry_ref: String,
    /// Attached target build placement ID (e.g. `"B"`).
    pub(crate) target_placement_id: String,
    /// Functional support role.
    pub(crate) support_role: StepAdditiveSupportRole,
    /// Optional notes/metadata about this support.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_notes"
    )]
    pub(crate) notes: Option<String>,
}

/// Build-level process metadata stored strictly separate from design links and
/// shape representations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAdditiveProcessMetadata {
    /// Additive manufacturing process type (e.g. `"LPBF"`, `"DED"`, `"SLA"`).
    pub(crate) process_type: String,
    /// Optional nominal layer thickness in millimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_layer_thickness_mm"
    )]
    pub(crate) layer_thickness_mm: Option<f64>,
    /// Optional material / powder specification.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material_spec"
    )]
    pub(crate) material_spec: Option<String>,
    /// Optional freeform process notes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_notes"
    )]
    pub(crate) notes: Option<String>,
}

/// Structured diagnostic naming the exact affected build object.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepAdditiveDiagnostic {
    /// Stable `additive.*` diagnostic/loss code.
    pub(crate) code: String,
    /// Exact affected build object (e.g. `"placement:B"`, `"support:S1"`).
    pub(crate) affected_object: String,
    /// Human-readable description of the issue.
    pub(crate) message: String,
}

/// Canonical STEP-native record for an AP242 additive manufacturing build setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAdditiveManufacturingRecord {
    /// Stable record identity (`step:data:additive-manufacturing#<scope>`).
    pub(crate) id: Identity,
    /// Logical document/exchange scope.
    pub(crate) scope: String,
    /// Additive manufacturing setup identifier.
    pub(crate) setup_id: String,
    /// Design product definitions referenced by build placements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) product_definitions: Vec<StepAdditiveProductDefinition>,
    /// Build platform(s), explicitly typed as process resources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) build_platforms: Vec<StepAdditiveBuildPlatform>,
    /// Build-space placements of design product definitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) build_placements: Vec<StepAdditiveBuildPlacement>,
    /// Support structures attached to build placements, explicitly typed as process resources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) support_relationships: Vec<StepAdditiveSupportRelationship>,
    /// Process metadata kept separate from design links and shapes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_process_metadata"
    )]
    pub(crate) process_metadata: Option<StepAdditiveProcessMetadata>,
    /// Validation and schema-edition diagnostics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepAdditiveDiagnostic>,
}

impl StepAdditiveManufacturingRecord {
    /// Returns `true` when the record holds no additive build definitions,
    /// platforms, placements, supports, or process metadata.
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.product_definitions.is_empty()
            && self.build_platforms.is_empty()
            && self.build_placements.is_empty()
            && self.support_relationships.is_empty()
            && self.process_metadata.is_none()
    }
}

/// Separate inventory counts for delivered product instances vs process resources.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StepAdditiveInventory {
    /// Number of design product definitions in the build setup.
    pub(crate) product_definitions: usize,
    /// Number of placed product instances (placements).
    pub(crate) product_instances: usize,
    /// Number of build platforms (`ProcessResource`).
    pub(crate) platforms: usize,
    /// Number of support relationships (`ProcessResource`).
    pub(crate) supports: usize,
    /// Total process resources (`platforms + supports`), kept strictly
    /// separate from `product_instances`.
    pub(crate) process_resources: usize,
}

/// One line item in a downstream delivered-product BOM.
///
/// Build platforms and support structures can never appear here.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepAdditiveBomEntry {
    pub(crate) product_id: String,
    pub(crate) name: String,
    pub(crate) source_revision: String,
    pub(crate) quantity: usize,
    pub(crate) placement_ids: Vec<String>,
}

/// Sorts all collections deterministically by logical identity while preserving
/// duplicate identifiers so ambiguity checks still catch them.
pub(crate) fn canonicalize_record(record: &mut StepAdditiveManufacturingRecord) {
    record.product_definitions.sort_by(|a, b| {
        a.product_id
            .cmp(&b.product_id)
            .then_with(|| a.source_revision.cmp(&b.source_revision))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.design_link.cmp(&b.design_link))
    });
    record.build_platforms.sort_by(|a, b| {
        a.platform_id
            .cmp(&b.platform_id)
            .then_with(|| a.name.cmp(&b.name))
    });
    record.build_placements.sort_by(|a, b| {
        a.placement_id
            .cmp(&b.placement_id)
            .then_with(|| a.product_id.cmp(&b.product_id))
            .then_with(|| a.source_revision.cmp(&b.source_revision))
    });
    record.support_relationships.sort_by(|a, b| {
        a.support_id
            .cmp(&b.support_id)
            .then_with(|| a.target_placement_id.cmp(&b.target_placement_id))
            .then_with(|| a.geometry_ref.cmp(&b.geometry_ref))
    });
    record.diagnostics.sort();
    record.diagnostics.dedup();
}

/// Counts product definitions and placed product instances strictly separately
/// from process resources (build platforms + support structures).
#[cfg(test)]
pub(crate) fn count_build_inventory(
    record: &StepAdditiveManufacturingRecord,
) -> Result<StepAdditiveInventory, CodecError> {
    let platforms = record.build_platforms.len();
    let supports = record.support_relationships.len();
    let process_resources = platforms.checked_add(supports).ok_or_else(|| {
        CodecError::InvalidInput("additive process resource count overflow".to_owned())
    })?;
    Ok(StepAdditiveInventory {
        product_definitions: record.product_definitions.len(),
        product_instances: record.build_placements.len(),
        platforms,
        supports,
        process_resources,
    })
}

/// Builds the downstream delivered-product BOM.
///
/// Only iterates `product_definitions` and `build_placements`. Build platforms
/// and support structures are typed as `ProcessResource` and are **never**
/// read by this function, so they can never enter a downstream BOM as
/// purchased or delivered components—even when a placement target is removed
/// or a support target becomes ambiguous.
#[cfg(test)]
#[must_use]
pub(crate) fn downstream_bom(
    record: &StepAdditiveManufacturingRecord,
) -> Vec<StepAdditiveBomEntry> {
    let mut defs_by_id: BTreeMap<&str, Vec<&StepAdditiveProductDefinition>> = BTreeMap::new();
    for def in &record.product_definitions {
        defs_by_id
            .entry(def.product_id.as_str())
            .or_default()
            .push(def);
    }

    let mut entries: BTreeMap<(String, String), StepAdditiveBomEntry> = BTreeMap::new();
    for placement in &record.build_placements {
        let Some(matches) = defs_by_id.get(placement.product_id.as_str()) else {
            continue;
        };
        if matches.len() != 1 {
            continue;
        }
        let def = matches[0];
        let key = (def.product_id.clone(), def.source_revision.clone());
        let entry = entries.entry(key).or_insert_with(|| StepAdditiveBomEntry {
            product_id: def.product_id.clone(),
            name: def.name.clone(),
            source_revision: def.source_revision.clone(),
            quantity: 0,
            placement_ids: Vec::new(),
        });
        entry.quantity = entry.quantity.checked_add(1).unwrap_or(entry.quantity);
        entry.placement_ids.push(placement.placement_id.clone());
    }

    let mut out: Vec<StepAdditiveBomEntry> = entries.into_values().collect();
    for entry in &mut out {
        entry.placement_ids.sort();
    }
    out
}

/// Translates the build placement identified by `placement_id` by `delta_mm`
/// in build coordinates, preserving its rotation, explicit build orientation,
/// source revision, support association, sibling placements, and shared product
/// definition.
#[cfg(test)]
pub(crate) fn move_build_placement(
    record: &mut StepAdditiveManufacturingRecord,
    placement_id: &str,
    delta_mm: [f64; 3],
) -> Result<(), CodecError> {
    if delta_mm.iter().any(|v| !v.is_finite()) {
        return Err(CodecError::InvalidInput(format!(
            "non-finite translation delta for placement '{placement_id}'"
        )));
    }
    let mut matched_idx: Option<usize> = None;
    for (idx, placement) in record.build_placements.iter().enumerate() {
        if placement.placement_id == placement_id {
            if matched_idx.is_some() {
                return Err(CodecError::InvalidInput(format!(
                    "ambiguous build placement id '{placement_id}'"
                )));
            }
            matched_idx = Some(idx);
        }
    }
    let Some(idx) = matched_idx else {
        return Err(CodecError::InvalidInput(format!(
            "build placement '{placement_id}' not found"
        )));
    };
    let placement = &mut record.build_placements[idx];
    let nx = placement.transform[3] + delta_mm[0];
    let ny = placement.transform[7] + delta_mm[1];
    let nz = placement.transform[11] + delta_mm[2];
    if !nx.is_finite() || !ny.is_finite() || !nz.is_finite() {
        return Err(CodecError::InvalidInput(format!(
            "non-finite resulting transform for placement '{placement_id}'"
        )));
    }
    placement.transform[3] = nx;
    placement.transform[7] = ny;
    placement.transform[11] = nz;
    Ok(())
}

/// Removes the target product-definition link from build placement
/// `placement_id`, leaving sibling placements and process resources untouched.
/// Returns the previously referenced product ID.
#[cfg(test)]
pub(crate) fn remove_placement_target(
    record: &mut StepAdditiveManufacturingRecord,
    placement_id: &str,
) -> Result<String, CodecError> {
    let mut matched_idx: Option<usize> = None;
    for (idx, placement) in record.build_placements.iter().enumerate() {
        if placement.placement_id == placement_id {
            if matched_idx.is_some() {
                return Err(CodecError::InvalidInput(format!(
                    "ambiguous build placement id '{placement_id}'"
                )));
            }
            matched_idx = Some(idx);
        }
    }
    let Some(idx) = matched_idx else {
        return Err(CodecError::InvalidInput(format!(
            "build placement '{placement_id}' not found"
        )));
    };
    let previous = std::mem::take(&mut record.build_placements[idx].product_id);
    Ok(previous)
}

/// Updates the attached target build placement ID for support `support_id`.
#[cfg(test)]
pub(crate) fn set_support_target(
    record: &mut StepAdditiveManufacturingRecord,
    support_id: &str,
    target_placement_id: &str,
) -> Result<(), CodecError> {
    let mut matched_idx: Option<usize> = None;
    for (idx, support) in record.support_relationships.iter().enumerate() {
        if support.support_id == support_id {
            if matched_idx.is_some() {
                return Err(CodecError::InvalidInput(format!(
                    "ambiguous support id '{support_id}'"
                )));
            }
            matched_idx = Some(idx);
        }
    }
    let Some(idx) = matched_idx else {
        return Err(CodecError::InvalidInput(format!(
            "support relationship '{support_id}' not found"
        )));
    };
    record.support_relationships[idx].target_placement_id = target_placement_id.to_owned();
    Ok(())
}

/// Validates an additive manufacturing build record and returns typed
/// diagnostics naming the exact affected build object.
pub(crate) fn validate_additive_build(
    record: &StepAdditiveManufacturingRecord,
) -> Vec<StepAdditiveDiagnostic> {
    let mut diagnostics = Vec::new();

    let mut product_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for def in &record.product_definitions {
        let count = product_counts.entry(def.product_id.as_str()).or_insert(0);
        *count = count.checked_add(1).unwrap_or(*count);

        if let Some(exact) = &def.exact_shape_ref {
            if exact.role != StepAdditiveShapeRole::ExactBrep {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.shape-role-conflated".to_owned(),
                    affected_object: format!("product:{}", def.product_id),
                    message: format!(
                        "product '{}' carries exact_shape_ref '{}' with non-exact role '{}'",
                        def.product_id,
                        exact.shape_id,
                        exact.role.label()
                    ),
                });
            }
        }
        if let Some(tess) = &def.tessellated_shape_ref {
            if tess.role != StepAdditiveShapeRole::Tessellated {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.shape-role-conflated".to_owned(),
                    affected_object: format!("product:{}", def.product_id),
                    message: format!(
                        "product '{}' carries tessellated_shape_ref '{}' with non-tessellated role '{}'",
                        def.product_id,
                        tess.shape_id,
                        tess.role.label()
                    ),
                });
            }
        }
        if let (Some(exact), Some(tess)) = (&def.exact_shape_ref, &def.tessellated_shape_ref) {
            if exact.shape_id == tess.shape_id
                || exact.representation_ref == tess.representation_ref
            {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.shape-role-conflated".to_owned(),
                    affected_object: format!("product:{}", def.product_id),
                    message: format!(
                        "product '{}' conflates exact shape '{}' ({}) and tessellated shape '{}' ({})",
                        def.product_id,
                        exact.shape_id,
                        exact.representation_ref,
                        tess.shape_id,
                        tess.representation_ref
                    ),
                });
            }
        }
    }

    let mut platform_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for platform in &record.build_platforms {
        let count = platform_counts
            .entry(platform.platform_id.as_str())
            .or_insert(0);
        *count = count.checked_add(1).unwrap_or(*count);
    }

    let mut placement_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for placement in &record.build_placements {
        let count = placement_counts
            .entry(placement.placement_id.as_str())
            .or_insert(0);
        *count = count.checked_add(1).unwrap_or(*count);
    }

    for placement in &record.build_placements {
        if placement.product_id.trim().is_empty() {
            diagnostics.push(StepAdditiveDiagnostic {
                code: "additive.missing-placement-target".to_owned(),
                affected_object: format!("placement:{}", placement.placement_id),
                message: format!(
                    "build placement '{}' has no target product definition",
                    placement.placement_id
                ),
            });
        } else {
            let match_count = product_counts
                .get(placement.product_id.as_str())
                .copied()
                .unwrap_or(0);
            if match_count != 1 {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.missing-placement-target".to_owned(),
                    affected_object: format!("placement:{}", placement.placement_id),
                    message: format!(
                        "build placement '{}' references product definition '{}' with {} match(es)",
                        placement.placement_id, placement.product_id, match_count
                    ),
                });
            }
        }
        if let Some(platform_id) = placement.platform_id.as_deref() {
            let match_count = platform_counts.get(platform_id).copied().unwrap_or(0);
            if match_count != 1 {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.missing-placement-target".to_owned(),
                    affected_object: format!("placement:{}", placement.placement_id),
                    message: format!(
                        "build placement '{}' references build platform '{}' with {} match(es)",
                        placement.placement_id, platform_id, match_count
                    ),
                });
            }
        }
        if placement.transform.iter().any(|v| !v.is_finite())
            || placement
                .build_orientation_deg
                .iter()
                .any(|v| !v.is_finite())
        {
            diagnostics.push(StepAdditiveDiagnostic {
                code: "additive.setup-reduced".to_owned(),
                affected_object: format!("placement:{}", placement.placement_id),
                message: format!(
                    "build placement '{}' contains non-finite transform or orientation values",
                    placement.placement_id
                ),
            });
        }
    }

    let mut support_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for support in &record.support_relationships {
        let count = support_counts
            .entry(support.support_id.as_str())
            .or_insert(0);
        *count = count.checked_add(1).unwrap_or(*count);
    }

    for support in &record.support_relationships {
        let target = support.target_placement_id.trim();
        let match_count = if target.is_empty() {
            0
        } else {
            placement_counts.get(target).copied().unwrap_or(0)
        };
        if match_count != 1 {
            diagnostics.push(StepAdditiveDiagnostic {
                code: "additive.ambiguous-support-target".to_owned(),
                affected_object: format!("support:{}", support.support_id),
                message: format!(
                    "support '{}' targets build placement '{}' with {} match(es); process resource remains excluded from downstream BOM",
                    support.support_id, support.target_placement_id, match_count
                ),
            });
        }
        if support_counts
            .get(support.support_id.as_str())
            .copied()
            .unwrap_or(0)
            > 1
        {
            diagnostics.push(StepAdditiveDiagnostic {
                code: "additive.ambiguous-support-target".to_owned(),
                affected_object: format!("support:{}", support.support_id),
                message: format!(
                    "support '{}' shares a duplicate support identifier",
                    support.support_id
                ),
            });
        }
    }

    if let Some(meta) = &record.process_metadata {
        if let Some(thickness) = meta.layer_thickness_mm {
            if !thickness.is_finite() || thickness <= 0.0 {
                diagnostics.push(StepAdditiveDiagnostic {
                    code: "additive.setup-reduced".to_owned(),
                    affected_object: format!("setup:{}", record.setup_id),
                    message: format!(
                        "additive setup '{}' declares invalid layer thickness '{thickness}'",
                        record.setup_id
                    ),
                });
            }
        }
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}
