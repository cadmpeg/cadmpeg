// SPDX-License-Identifier: Apache-2.0
//! AP242 electrical wire harness data model, pure edit/validation helpers, and
//! independent comparison routines (`#5573`).
//!
//! Covers reused connector definitions and occurrences (`J1`, `J2`), contact/pin
//! local IDs, physical route nodes and segments (shared trunks and branches),
//! wire connectivity with ordered segment references, computed geometric route
//! length kept strictly separate from supplied cut length, and groupings
//! (bundles, harness assemblies, sleeves, protections, clamps, clips).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

const LENGTH_TOL_MM: f64 = 1e-6;
#[cfg(test)]
const COLLINEAR_EPS: f64 = 1e-6;
#[cfg(test)]
const DIR_NORM_EPS: f64 = 1e-12;

cadmpeg_core::named_optional_field!(deserialize_cavity_index, u32, "cavity_index");
cadmpeg_core::named_optional_field!(
    deserialize_definition_contact_id,
    String,
    "definition_contact_id"
);
cadmpeg_core::named_optional_field!(deserialize_start_node_id, String, "start_node_id");
cadmpeg_core::named_optional_field!(deserialize_end_node_id, String, "end_node_id");
cadmpeg_core::named_optional_field!(
    deserialize_supplied_cut_length_mm,
    f64,
    "supplied_cut_length_mm"
);
cadmpeg_core::named_optional_field!(deserialize_signal_name, String, "signal_name");
cadmpeg_core::named_optional_field!(deserialize_gauge_mm2, f64, "gauge_mm2");
cadmpeg_core::named_optional_field!(deserialize_color, String, "color");
cadmpeg_core::named_optional_field!(deserialize_xml_schema_version, String, "xml_schema_version");
cadmpeg_core::named_optional_field!(deserialize_xml_namespace, String, "xml_namespace");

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

/// Stable identity for a harness record scoped to `scope`.
pub(crate) fn harness_identity(scope: &str) -> Identity {
    ids::data(
        kind!("harness"),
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

/// Returns a 4x4 row-major translation transform matrix in millimetres.
#[cfg(test)]
#[must_use]
pub(crate) const fn mat4_translate(x: f64, y: f64, z: f64) -> [f64; 16] {
    [
        1.0, 0.0, 0.0, x, //
        0.0, 1.0, 0.0, y, //
        0.0, 0.0, 1.0, z, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// One contact/pin definition inside a reusable connector definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepContactDefinition {
    /// Local pin identifier inside the connector (e.g. `"1"`, `"2"`).
    pub(crate) local_id: String,
    /// Human-readable contact label.
    pub(crate) label: String,
    /// Contact position in the connector's local coordinate frame (mm).
    pub(crate) local_position_mm: [f64; 3],
    /// Optional numeric cavity index.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cavity_index"
    )]
    pub(crate) cavity_index: Option<u32>,
}

/// Reusable connector definition shared by one or more occurrences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepConnectorDefinition {
    /// Stable logical connector definition ID.
    pub(crate) definition_id: String,
    /// Display name / part number.
    pub(crate) name: String,
    /// Contacts declared on the connector definition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) contacts: Vec<StepContactDefinition>,
}

/// One instantiated contact/pin on a specific connector occurrence.
///
/// Stored per occurrence so removing a pin or introducing a duplicate local ID
/// on one occurrence (`J2.2`) does not mutate the shared definition or sibling
/// occurrences (`J1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepContactInstance {
    /// Local pin identifier on this occurrence (e.g. `"1"`, `"2"`).
    pub(crate) local_id: String,
    /// Optional reference to the originating definition contact ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition_contact_id"
    )]
    pub(crate) definition_contact_id: Option<String>,
    /// Human-readable contact label.
    pub(crate) label: String,
    /// Contact position in the occurrence's local coordinate frame (mm).
    pub(crate) local_position_mm: [f64; 3],
}

/// One placed occurrence of a connector definition (e.g. `J1`, `J2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepConnectorOccurrence {
    /// Stable logical occurrence ID (e.g. `"J1"`, `"J2"`).
    pub(crate) occurrence_id: String,
    /// Referenced [`StepConnectorDefinition::definition_id`].
    pub(crate) definition_id: String,
    /// Full assembly occurrence path (e.g. `"HARNESS/J1"`).
    pub(crate) occurrence_path: String,
    /// Display label.
    pub(crate) label: String,
    /// 4x4 row-major placement transform in millimetres.
    pub(crate) placement: [f64; 16],
    /// Instantiated contacts/pins on this occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) contacts: Vec<StepContactInstance>,
}

/// Topological role of a harness route node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepRouteNodeKind {
    Connector,
    Branch,
    End,
    Splice,
    Clamp,
    Other(String),
}

impl StepRouteNodeKind {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Connector => "connector",
            Self::Branch => "branch",
            Self::End => "end",
            Self::Splice => "splice",
            Self::Clamp => "clamp",
            Self::Other(other) => other.as_str(),
        }
    }

    pub(crate) fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "connector" => Self::Connector,
            "branch" => Self::Branch,
            "end" => Self::End,
            "splice" => Self::Splice,
            "clamp" => Self::Clamp,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// A topological junction or endpoint in the physical harness network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRouteNode {
    /// Stable logical node ID.
    pub(crate) node_id: String,
    /// Display label.
    pub(crate) label: String,
    /// 3D position in harness coordinates (mm).
    pub(crate) position_mm: [f64; 3],
    /// Node role.
    pub(crate) node_kind: StepRouteNodeKind,
}

/// Role of a physical harness route segment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepRouteSegmentRole {
    Trunk,
    Branch,
    Lead,
    Other(String),
}

impl StepRouteSegmentRole {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Trunk => "trunk",
            Self::Branch => "branch",
            Self::Lead => "lead",
            Self::Other(other) => other.as_str(),
        }
    }

    pub(crate) fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "trunk" => Self::Trunk,
            "branch" => Self::Branch,
            "lead" => Self::Lead,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// One physical route segment shared or owned by wires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRouteSegment {
    /// Stable logical segment ID (e.g. `"T1"`, `"B1"`).
    pub(crate) segment_id: String,
    /// Display label.
    pub(crate) label: String,
    /// Optional start route node ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_start_node_id"
    )]
    pub(crate) start_node_id: Option<String>,
    /// Optional end route node ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_end_node_id"
    )]
    pub(crate) end_node_id: Option<String>,
    /// Segment role (`trunk`, `branch`, `lead`, ...).
    pub(crate) role: StepRouteSegmentRole,
    /// Ordered 3D polyline points along the segment in millimetres.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) polyline_mm: Vec<[f64; 3]>,
}

impl StepRouteSegment {
    /// Computes the geometric arc length of the segment's polyline in mm.
    #[must_use]
    pub(crate) fn computed_length_mm(&self) -> f64 {
        let mut total = 0.0_f64;
        for pair in self.polyline_mm.windows(2) {
            total += point_distance_mm(pair[0], pair[1]);
        }
        total
    }
}

/// One wire termination endpoint referencing `(connector_occurrence_id, contact_local_id)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepWireEndpoint {
    /// Referenced [`StepConnectorOccurrence::occurrence_id`].
    pub(crate) connector_occurrence_id: String,
    /// Referenced [`StepContactInstance::local_id`] within that occurrence.
    pub(crate) contact_local_id: String,
}

impl StepWireEndpoint {
    #[must_use]
    pub(crate) fn display(&self) -> String {
        format!("{}.{}", self.connector_occurrence_id, self.contact_local_id)
    }
}

/// One logical/physical wire with explicit endpoints, ordered route segment
/// references, and separately stored supplied cut length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepHarnessWire {
    /// Stable logical wire ID (e.g. `"W1"`, `"W2"`).
    pub(crate) wire_id: String,
    /// Display label.
    pub(crate) label: String,
    /// Origin termination.
    pub(crate) from: StepWireEndpoint,
    /// Destination termination.
    pub(crate) to: StepWireEndpoint,
    /// Ordered physical route segment IDs traversed by this wire.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) route_segment_ids: Vec<String>,
    /// Supplied cut length in millimetres — preserved separately from computed
    /// route geometry length and never overwritten by route edits.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_supplied_cut_length_mm"
    )]
    pub(crate) supplied_cut_length_mm: Option<f64>,
    /// Optional electrical signal name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_signal_name"
    )]
    pub(crate) signal_name: Option<String>,
    /// Optional wire cross-section gauge (mm^2).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_gauge_mm2"
    )]
    pub(crate) gauge_mm2: Option<f64>,
    /// Optional insulation color name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_color"
    )]
    pub(crate) color: Option<String>,
}

/// Comparison of computed geometric route length and supplied cut length.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WireLengthSummary {
    /// Sum of geometric segment lengths along the wire's route (mm).
    pub(crate) computed_route: f64,
    /// Supplied cut length (mm), if declared.
    pub(crate) supplied_cut: Option<f64>,
    /// `supplied_cut - computed_route` (mm) when supplied cut length is present.
    pub(crate) slack: Option<f64>,
}

impl StepHarnessWire {
    /// Computes the geometric route length across `route_segment_ids`.
    /// Returns `None` if any referenced segment ID is missing.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn computed_route_length_mm(&self, record: &StepHarnessRecord) -> Option<f64> {
        let seg_map: BTreeMap<&str, &StepRouteSegment> = record
            .route_segments
            .iter()
            .map(|seg| (seg.segment_id.as_str(), seg))
            .collect();
        let mut total = 0.0_f64;
        for seg_id in &self.route_segment_ids {
            let seg = seg_map.get(seg_id.as_str())?;
            total += seg.computed_length_mm();
        }
        Some(total)
    }

    /// Returns computed route length alongside supplied cut length without
    /// conflating or overwriting either value.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn length_summary(&self, record: &StepHarnessRecord) -> Option<WireLengthSummary> {
        let computed_route = self.computed_route_length_mm(record)?;
        let slack = self.supplied_cut_length_mm.map(|cut| cut - computed_route);
        Some(WireLengthSummary {
            computed_route,
            supplied_cut: self.supplied_cut_length_mm,
            slack,
        })
    }
}

/// Kind of harness grouping / protection / fixture.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepHarnessGroupKind {
    Bundle,
    HarnessAssembly,
    Sleeve,
    Protection,
    Clamp,
    Clip,
    Other(String),
}

impl StepHarnessGroupKind {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Bundle => "bundle",
            Self::HarnessAssembly => "harness_assembly",
            Self::Sleeve => "sleeve",
            Self::Protection => "protection",
            Self::Clamp => "clamp",
            Self::Clip => "clip",
            Self::Other(other) => other.as_str(),
        }
    }

    pub(crate) fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bundle" => Self::Bundle,
            "harness_assembly" => Self::HarnessAssembly,
            "sleeve" => Self::Sleeve,
            "protection" => Self::Protection,
            "clamp" => Self::Clamp,
            "clip" => Self::Clip,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// One bundle, harness assembly, sleeve, protection, clamp, or clip grouping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepHarnessGrouping {
    /// Stable logical group ID.
    pub(crate) group_id: String,
    /// Display label.
    pub(crate) label: String,
    /// Grouping role.
    pub(crate) kind: StepHarnessGroupKind,
    /// Member route segment IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) member_segment_ids: Vec<String>,
    /// Member wire IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) member_wire_ids: Vec<String>,
    /// Member connector occurrence IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) member_occurrence_ids: Vec<String>,
}

/// One validation diagnostic attached to a harness record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepHarnessDiagnostic {
    /// Stable `harness.*` diagnostic/loss code.
    pub(crate) code: String,
    /// Exact affected wire, endpoint, route segment, occurrence, or group path.
    pub(crate) affected_path: String,
    /// Human-readable explanation.
    pub(crate) message: String,
}

/// Canonical container stored under `native.step.harness`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepHarnessRecord {
    /// Stable native record identity (`step:file:harness#<scope>`).
    pub(crate) id: Identity,
    /// Logical harness scope name.
    pub(crate) scope: String,
    /// Optional declared AP242 Domain Model XML schema version (e.g. `"10303-4442-ed-5"`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_xml_schema_version"
    )]
    pub(crate) xml_schema_version: Option<String>,
    /// Optional declared AP242 Domain Model XML namespace URI.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_xml_namespace"
    )]
    pub(crate) xml_namespace: Option<String>,
    /// Reusable connector definitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) connector_definitions: Vec<StepConnectorDefinition>,
    /// Placed connector occurrences (`J1`, `J2`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) connector_occurrences: Vec<StepConnectorOccurrence>,
    /// Route network nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) route_nodes: Vec<StepRouteNode>,
    /// Physical route segments (shared trunks and individual branches).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) route_segments: Vec<StepRouteSegment>,
    /// Wires and endpoint connectivity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) wires: Vec<StepHarnessWire>,
    /// Bundles, harness assemblies, sleeves, protections, clamps, clips.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) groupings: Vec<StepHarnessGrouping>,
    /// Validation diagnostics populated by [`validate_harness`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepHarnessDiagnostic>,
}

impl StepHarnessRecord {
    /// Returns `true` when no harness definitions, occurrences, routes, wires,
    /// groupings, or diagnostics are present.
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.connector_definitions.is_empty()
            && self.connector_occurrences.is_empty()
            && self.route_nodes.is_empty()
            && self.route_segments.is_empty()
            && self.wires.is_empty()
            && self.groupings.is_empty()
            && self.diagnostics.is_empty()
    }
}

/// Computes Euclidean distance between two 3D points in mm.
#[must_use]
pub(crate) fn point_distance_mm(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Canonicalizes a harness record into deterministic, record-order-independent order.
///
/// Each wire's `route_segment_ids` sequence is intentionally preserved in traversal
/// order. Duplicate contact local IDs on an occurrence are preserved so validation
/// can report ambiguity faithfully.
pub(crate) fn canonicalize_record(record: &mut StepHarnessRecord) {
    for def in &mut record.connector_definitions {
        def.contacts
            .sort_by(|a, b| a.local_id.cmp(&b.local_id).then(a.label.cmp(&b.label)));
    }
    record
        .connector_definitions
        .sort_by(|a, b| a.definition_id.cmp(&b.definition_id));

    for occ in &mut record.connector_occurrences {
        occ.contacts
            .sort_by(|a, b| a.local_id.cmp(&b.local_id).then(a.label.cmp(&b.label)));
    }
    record
        .connector_occurrences
        .sort_by(|a, b| a.occurrence_id.cmp(&b.occurrence_id));

    record.route_nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    record
        .route_segments
        .sort_by(|a, b| a.segment_id.cmp(&b.segment_id));
    record.wires.sort_by(|a, b| a.wire_id.cmp(&b.wire_id));

    for group in &mut record.groupings {
        group.member_segment_ids.sort();
        group.member_segment_ids.dedup();
        group.member_wire_ids.sort();
        group.member_wire_ids.dedup();
        group.member_occurrence_ids.sort();
        group.member_occurrence_ids.dedup();
    }
    record.groupings.sort_by(|a, b| a.group_id.cmp(&b.group_id));

    record.diagnostics.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then(a.affected_path.cmp(&b.affected_path))
            .then(a.message.cmp(&b.message))
    });
    record.diagnostics.dedup();
}

/// Validates a harness record and returns deterministic `harness.*` diagnostics.
///
/// Specifically:
/// - Unresolved connector occurrences or missing contact IDs emit `harness.unresolved-pin`
///   naming the exact wire and endpoint (e.g. `wire:W1:to:J2.2`).
/// - Duplicate contact local IDs on an occurrence emit `harness.duplicate-pin-id`
///   naming every affected wire end (and the occurrence pin itself if unused).
/// - Missing route segments emit `harness.segment-missing`.
/// - Supplied cut lengths shorter than computed route lengths emit
///   `harness.route-cut-length-diverged`. Valid slack (`supplied >= computed`)
///   is preserved silently without raising an error.
/// - Unknown declared `xml_schema_version` emits `harness.schema-mismatch`.
#[must_use]
pub(crate) fn validate_harness(record: &StepHarnessRecord) -> Vec<StepHarnessDiagnostic> {
    let mut diags = Vec::new();

    if let Some(version_id) = record.xml_schema_version.as_deref() {
        if crate::options::Ap242XmlSchemaVersion::from_version_id(version_id)
            .is_none_or(|v| !v.is_domain_model())
        {
            diags.push(StepHarnessDiagnostic {
                code: "harness.schema-mismatch".to_owned(),
                affected_path: format!("harness:{}:xml_schema_version", record.scope),
                message: format!(
                    "harness '{}' declares unrecognized AP242 Domain Model XML schema version '{version_id}'",
                    record.scope
                ),
            });
        }
    }

    let def_ids: BTreeSet<&str> = record
        .connector_definitions
        .iter()
        .map(|d| d.definition_id.as_str())
        .collect();

    let mut occ_map: BTreeMap<&str, &StepConnectorOccurrence> = BTreeMap::new();
    let mut occ_pin_counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for occ in &record.connector_occurrences {
        if !def_ids.contains(occ.definition_id.as_str()) {
            diags.push(StepHarnessDiagnostic {
                code: "harness.unresolved-pin".to_owned(),
                affected_path: format!("occurrence:{}", occ.occurrence_id),
                message: format!(
                    "connector occurrence '{}' references missing connector definition '{}'",
                    occ.occurrence_id, occ.definition_id
                ),
            });
        }
        occ_map.insert(occ.occurrence_id.as_str(), occ);
        for contact in &occ.contacts {
            let entry = occ_pin_counts
                .entry((occ.occurrence_id.as_str(), contact.local_id.as_str()))
                .or_insert(0);
            *entry = entry.checked_add(1).unwrap_or(*entry);
        }
    }

    // Track which duplicate pins are already reported via wire endpoints.
    let mut reported_dup_pins: BTreeSet<(&str, &str)> = BTreeSet::new();

    let seg_map: BTreeMap<&str, &StepRouteSegment> = record
        .route_segments
        .iter()
        .map(|s| (s.segment_id.as_str(), s))
        .collect();
    let node_ids: BTreeSet<&str> = record
        .route_nodes
        .iter()
        .map(|n| n.node_id.as_str())
        .collect();
    let wire_ids: BTreeSet<&str> = record.wires.iter().map(|w| w.wire_id.as_str()).collect();

    for seg in &record.route_segments {
        if let Some(start) = seg.start_node_id.as_deref() {
            if !node_ids.contains(start) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.segment-missing".to_owned(),
                    affected_path: format!("route:{}:start:{start}", seg.segment_id),
                    message: format!(
                        "route segment '{}' references missing start node '{start}'",
                        seg.segment_id
                    ),
                });
            }
        }
        if let Some(end) = seg.end_node_id.as_deref() {
            if !node_ids.contains(end) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.segment-missing".to_owned(),
                    affected_path: format!("route:{}:end:{end}", seg.segment_id),
                    message: format!(
                        "route segment '{}' references missing end node '{end}'",
                        seg.segment_id
                    ),
                });
            }
        }
    }

    for wire in &record.wires {
        for (end_role, endpoint) in [("from", &wire.from), ("to", &wire.to)] {
            let occ_id = endpoint.connector_occurrence_id.as_str();
            let pin_id = endpoint.contact_local_id.as_str();
            let path = format!("wire:{}:{end_role}:{}", wire.wire_id, endpoint.display());
            if !occ_map.contains_key(occ_id) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.unresolved-pin".to_owned(),
                    affected_path: path,
                    message: format!(
                        "wire '{}' {end_role} endpoint '{}' references missing connector occurrence '{occ_id}'",
                        wire.wire_id,
                        endpoint.display()
                    ),
                });
                continue;
            }
            let count = occ_pin_counts.get(&(occ_id, pin_id)).copied().unwrap_or(0);
            if count == 0 {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.unresolved-pin".to_owned(),
                    affected_path: path,
                    message: format!(
                        "wire '{}' {end_role} endpoint '{}' is unresolved: contact '{pin_id}' is missing on occurrence '{occ_id}'",
                        wire.wire_id,
                        endpoint.display()
                    ),
                });
            } else if count > 1 {
                reported_dup_pins.insert((occ_id, pin_id));
                diags.push(StepHarnessDiagnostic {
                    code: "harness.duplicate-pin-id".to_owned(),
                    affected_path: path,
                    message: format!(
                        "wire '{}' {end_role} endpoint '{}' is ambiguous: contact local ID '{pin_id}' appears {count} times on occurrence '{occ_id}'",
                        wire.wire_id,
                        endpoint.display()
                    ),
                });
            }
        }

        let mut missing_seg = false;
        let mut computed_mm = 0.0_f64;
        for seg_id in &wire.route_segment_ids {
            if let Some(seg) = seg_map.get(seg_id.as_str()) {
                computed_mm += seg.computed_length_mm();
            } else {
                missing_seg = true;
                diags.push(StepHarnessDiagnostic {
                    code: "harness.segment-missing".to_owned(),
                    affected_path: format!("wire:{}:route:{seg_id}", wire.wire_id),
                    message: format!(
                        "wire '{}' references missing route segment '{seg_id}'",
                        wire.wire_id
                    ),
                });
            }
        }

        if !missing_seg {
            if let Some(cut_mm) = wire.supplied_cut_length_mm {
                if !cut_mm.is_finite() || cut_mm < 0.0 {
                    diags.push(StepHarnessDiagnostic {
                        code: "harness.route-cut-length-diverged".to_owned(),
                        affected_path: format!("wire:{}:cut_length", wire.wire_id),
                        message: format!(
                            "wire '{}' has invalid supplied cut length {cut_mm} mm",
                            wire.wire_id
                        ),
                    });
                } else if cut_mm + LENGTH_TOL_MM < computed_mm {
                    diags.push(StepHarnessDiagnostic {
                        code: "harness.route-cut-length-diverged".to_owned(),
                        affected_path: format!("wire:{}:cut_length", wire.wire_id),
                        message: format!(
                            "wire '{}' supplied cut length {cut_mm:.3} mm is shorter than computed route length {computed_mm:.3} mm",
                            wire.wire_id
                        ),
                    });
                }
            }
        }
    }

    for ((occ_id, pin_id), count) in occ_pin_counts {
        if count > 1 && !reported_dup_pins.contains(&(occ_id, pin_id)) {
            diags.push(StepHarnessDiagnostic {
                code: "harness.duplicate-pin-id".to_owned(),
                affected_path: format!("occurrence:{occ_id}:{pin_id}"),
                message: format!(
                    "connector occurrence '{occ_id}' has duplicate contact local ID '{pin_id}' ({count} instances)"
                ),
            });
        }
    }

    for group in &record.groupings {
        for seg_id in &group.member_segment_ids {
            if !seg_map.contains_key(seg_id.as_str()) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.grouping-unrepresentable".to_owned(),
                    affected_path: format!("group:{}:route:{seg_id}", group.group_id),
                    message: format!(
                        "group '{}' references missing route segment '{seg_id}'",
                        group.group_id
                    ),
                });
            }
        }
        for wire_id in &group.member_wire_ids {
            if !wire_ids.contains(wire_id.as_str()) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.grouping-unrepresentable".to_owned(),
                    affected_path: format!("group:{}:wire:{wire_id}", group.group_id),
                    message: format!(
                        "group '{}' references missing wire '{wire_id}'",
                        group.group_id
                    ),
                });
            }
        }
        for occ_id in &group.member_occurrence_ids {
            if !occ_map.contains_key(occ_id.as_str()) {
                diags.push(StepHarnessDiagnostic {
                    code: "harness.grouping-unrepresentable".to_owned(),
                    affected_path: format!("group:{}:occurrence:{occ_id}", group.group_id),
                    message: format!(
                        "group '{}' references missing connector occurrence '{occ_id}'",
                        group.group_id
                    ),
                });
            }
        }
    }

    diags.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then(a.affected_path.cmp(&b.affected_path))
            .then(a.message.cmp(&b.message))
    });
    diags.dedup();
    diags
}

/// Returns wires whose both endpoints resolve unambiguously and whose route
/// segments are all present.
#[cfg(test)]
#[must_use]
pub(crate) fn resolved_wires(record: &StepHarnessRecord) -> Vec<&StepHarnessWire> {
    let diags = validate_harness(record);
    record
        .wires
        .iter()
        .filter(|wire| {
            let prefix = format!("wire:{}:", wire.wire_id);
            !diags.iter().any(|d| {
                d.affected_path.starts_with(&prefix)
                    && matches!(
                        d.code.as_str(),
                        "harness.unresolved-pin"
                            | "harness.duplicate-pin-id"
                            | "harness.segment-missing"
                    )
            })
        })
        .collect()
}

/// Returns a clone of `record` with `connector_occurrences` reordered to match
/// `order` (preserving any occurrences not listed at the end in existing order).
#[cfg(test)]
#[must_use]
pub(crate) fn reorder_connectors(record: &StepHarnessRecord, order: &[&str]) -> StepHarnessRecord {
    let mut next = record.clone();
    let mut remaining = std::mem::take(&mut next.connector_occurrences);
    let mut reordered = Vec::with_capacity(remaining.len());
    for occ_id in order {
        if let Some(pos) = remaining.iter().position(|o| o.occurrence_id == *occ_id) {
            reordered.push(remaining.remove(pos));
        }
    }
    reordered.extend(remaining);
    next.connector_occurrences = reordered;
    next
}

/// Moves a wire's branch endpoint by `delta_mm` along the direction of its last
/// straight route segment, updating the route geometry and returning the new
/// computed total route length in mm.
///
/// The wire's `supplied_cut_length_mm` is **never** modified.
#[cfg(test)]
pub(crate) fn move_wire_branch_end(
    record: &mut StepHarnessRecord,
    wire_id: &str,
    delta_mm: f64,
) -> Result<f64, String> {
    if !delta_mm.is_finite() {
        return Err(format!(
            "non-finite branch-end delta {delta_mm} for wire '{wire_id}'"
        ));
    }
    let last_seg_id = record
        .wires
        .iter()
        .find(|w| w.wire_id == wire_id)
        .ok_or_else(|| format!("wire '{wire_id}' not found"))?
        .route_segment_ids
        .last()
        .cloned()
        .ok_or_else(|| format!("wire '{wire_id}' has no route segments"))?;

    let seg = record
        .route_segments
        .iter_mut()
        .find(|s| s.segment_id == last_seg_id)
        .ok_or_else(|| {
            format!("wire '{wire_id}' references missing last route segment '{last_seg_id}'")
        })?;
    if seg.polyline_mm.len() < 2 {
        return Err(format!(
            "route segment '{last_seg_id}' has fewer than 2 points"
        ));
    }
    let last_idx = seg
        .polyline_mm
        .len()
        .checked_sub(1)
        .ok_or_else(|| "empty polyline".to_owned())?;
    let prev_idx = last_idx
        .checked_sub(1)
        .ok_or_else(|| "single-point polyline".to_owned())?;
    let p_prev = seg.polyline_mm[prev_idx];
    let p_last = seg.polyline_mm[last_idx];
    let dx = p_last[0] - p_prev[0];
    let dy = p_last[1] - p_prev[1];
    let dz = p_last[2] - p_prev[2];
    let norm = (dx * dx + dy * dy + dz * dz).sqrt();
    if norm <= DIR_NORM_EPS {
        return Err(format!(
            "last sub-segment of '{last_seg_id}' has zero length"
        ));
    }
    let dir = [dx / norm, dy / norm, dz / norm];

    // Confirm the segment is straight along its last span when it has > 2 points.
    if seg.polyline_mm.len() > 2 {
        for pair in seg.polyline_mm.windows(2) {
            let sdx = pair[1][0] - pair[0][0];
            let sdy = pair[1][1] - pair[0][1];
            let sdz = pair[1][2] - pair[0][2];
            let snorm = (sdx * sdx + sdy * sdy + sdz * sdz).sqrt();
            if snorm <= DIR_NORM_EPS {
                continue;
            }
            let dot = (sdx * dir[0] + sdy * dir[1] + sdz * dir[2]) / snorm;
            if (dot.abs() - 1.0).abs() > COLLINEAR_EPS {
                return Err(format!(
                    "last segment '{last_seg_id}' of wire '{wire_id}' is not straight"
                ));
            }
        }
    }

    let moved = [
        p_last[0] + dir[0] * delta_mm,
        p_last[1] + dir[1] * delta_mm,
        p_last[2] + dir[2] * delta_mm,
    ];
    seg.polyline_mm[last_idx] = moved;
    let end_node_id = seg.end_node_id.clone();
    if let Some(node_id) = end_node_id {
        if let Some(node) = record.route_nodes.iter_mut().find(|n| n.node_id == node_id) {
            node.position_mm = moved;
        }
    }

    record.diagnostics = validate_harness(record);
    let wire = record
        .wires
        .iter()
        .find(|w| w.wire_id == wire_id)
        .ok_or_else(|| format!("wire '{wire_id}' vanished"))?;
    wire.computed_route_length_mm(record)
        .ok_or_else(|| format!("wire '{wire_id}' route length could not be recomputed"))
}

/// Removes `contact_local_id` from `occurrence_id` and refreshes diagnostics.
#[cfg(test)]
pub(crate) fn remove_connector_pin(
    record: &mut StepHarnessRecord,
    occurrence_id: &str,
    contact_local_id: &str,
) -> Result<usize, String> {
    let occ = record
        .connector_occurrences
        .iter_mut()
        .find(|o| o.occurrence_id == occurrence_id)
        .ok_or_else(|| format!("connector occurrence '{occurrence_id}' not found"))?;
    let before = occ.contacts.len();
    occ.contacts.retain(|c| c.local_id != contact_local_id);
    let removed = before
        .checked_sub(occ.contacts.len())
        .ok_or_else(|| format!("contact count grew while removing '{contact_local_id}'"))?;
    record.diagnostics = validate_harness(record);
    Ok(removed)
}

/// Introduces a duplicate contact local ID on `occurrence_id`:
/// - If `target_local_id == duplicate_local_id`, appends a duplicate contact instance
///   with that local ID.
/// - Otherwise rewrites `target_local_id`'s local ID to `duplicate_local_id`.
#[cfg(test)]
pub(crate) fn duplicate_connector_pin_id(
    record: &mut StepHarnessRecord,
    occurrence_id: &str,
    target_local_id: &str,
    duplicate_local_id: &str,
) -> Result<(), String> {
    let occ = record
        .connector_occurrences
        .iter_mut()
        .find(|o| o.occurrence_id == occurrence_id)
        .ok_or_else(|| format!("connector occurrence '{occurrence_id}' not found"))?;
    let idx = occ
        .contacts
        .iter()
        .position(|c| c.local_id == target_local_id)
        .ok_or_else(|| {
            format!("contact '{target_local_id}' not found on occurrence '{occurrence_id}'")
        })?;
    if target_local_id == duplicate_local_id {
        let mut copy = occ.contacts[idx].clone();
        copy.label = format!("{}-dup", copy.label);
        occ.contacts.push(copy);
    } else {
        occ.contacts[idx].local_id = duplicate_local_id.to_owned();
    }
    record.diagnostics = validate_harness(record);
    Ok(())
}

/// Result of comparing one independent harness dimension.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HarnessDimensionDiff {
    pub(crate) equal: bool,
    pub(crate) differences: Vec<String>,
}

/// Independent comparison across physical geometry, wire list, connectivity,
/// and grouping so edits in one dimension never mask or alias another.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HarnessComparison {
    pub(crate) physical_geometry: HarnessDimensionDiff,
    pub(crate) wire_list: HarnessDimensionDiff,
    pub(crate) connectivity: HarnessDimensionDiff,
    pub(crate) grouping: HarnessDimensionDiff,
}

#[cfg(test)]
fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= LENGTH_TOL_MM
}

#[cfg(test)]
fn approx_opt_eq(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => approx_eq(x, y),
        _ => false,
    }
}

/// Compares connector placements, route node positions, and physical route
/// segment polylines/lengths independently of wire list, connectivity, or grouping.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_physical_geometry(
    a: &StepHarnessRecord,
    b: &StepHarnessRecord,
) -> HarnessDimensionDiff {
    let mut differences = Vec::new();

    let occs_a: BTreeMap<&str, &[f64; 16]> = a
        .connector_occurrences
        .iter()
        .map(|o| (o.occurrence_id.as_str(), &o.placement))
        .collect();
    let occs_b: BTreeMap<&str, &[f64; 16]> = b
        .connector_occurrences
        .iter()
        .map(|o| (o.occurrence_id.as_str(), &o.placement))
        .collect();
    let all_occ_ids: BTreeSet<&str> = occs_a.keys().chain(occs_b.keys()).copied().collect();
    for id in all_occ_ids {
        match (occs_a.get(id), occs_b.get(id)) {
            (Some(ma), Some(mb)) => {
                if !ma.iter().zip(mb.iter()).all(|(x, y)| approx_eq(*x, *y)) {
                    differences.push(format!("connector placement changed: {id}"));
                }
            }
            (Some(_), None) => differences.push(format!("connector occurrence removed: {id}")),
            (None, Some(_)) => differences.push(format!("connector occurrence added: {id}")),
            (None, None) => {}
        }
    }

    let nodes_a: BTreeMap<&str, [f64; 3]> = a
        .route_nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n.position_mm))
        .collect();
    let nodes_b: BTreeMap<&str, [f64; 3]> = b
        .route_nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n.position_mm))
        .collect();
    let all_nodes: BTreeSet<&str> = nodes_a.keys().chain(nodes_b.keys()).copied().collect();
    for id in all_nodes {
        match (nodes_a.get(id), nodes_b.get(id)) {
            (Some(pa), Some(pb)) => {
                if point_distance_mm(*pa, *pb) > LENGTH_TOL_MM {
                    differences.push(format!("route node moved: {id}"));
                }
            }
            (Some(_), None) => differences.push(format!("route node removed: {id}")),
            (None, Some(_)) => differences.push(format!("route node added: {id}")),
            (None, None) => {}
        }
    }

    let segs_a: BTreeMap<&str, &StepRouteSegment> = a
        .route_segments
        .iter()
        .map(|s| (s.segment_id.as_str(), s))
        .collect();
    let segs_b: BTreeMap<&str, &StepRouteSegment> = b
        .route_segments
        .iter()
        .map(|s| (s.segment_id.as_str(), s))
        .collect();
    let all_segs: BTreeSet<&str> = segs_a.keys().chain(segs_b.keys()).copied().collect();
    for id in all_segs {
        match (segs_a.get(id), segs_b.get(id)) {
            (Some(sa), Some(sb)) => {
                let len_same = approx_eq(sa.computed_length_mm(), sb.computed_length_mm());
                let pts_same = sa.polyline_mm.len() == sb.polyline_mm.len()
                    && sa
                        .polyline_mm
                        .iter()
                        .zip(sb.polyline_mm.iter())
                        .all(|(p, q)| point_distance_mm(*p, *q) <= LENGTH_TOL_MM);
                if !len_same || !pts_same {
                    differences.push(format!(
                        "route segment geometry changed: {id} ({:.3} mm vs {:.3} mm)",
                        sa.computed_length_mm(),
                        sb.computed_length_mm()
                    ));
                }
            }
            (Some(_), None) => differences.push(format!("route segment removed: {id}")),
            (None, Some(_)) => differences.push(format!("route segment added: {id}")),
            (None, None) => {}
        }
    }

    HarnessDimensionDiff {
        equal: differences.is_empty(),
        differences,
    }
}

/// Compares wire IDs, labels, supplied cut lengths, signals, gauges, and colors
/// independently of physical geometry, connectivity, or grouping.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_wire_list(
    a: &StepHarnessRecord,
    b: &StepHarnessRecord,
) -> HarnessDimensionDiff {
    let mut differences = Vec::new();
    let wires_a: BTreeMap<&str, &StepHarnessWire> =
        a.wires.iter().map(|w| (w.wire_id.as_str(), w)).collect();
    let wires_b: BTreeMap<&str, &StepHarnessWire> =
        b.wires.iter().map(|w| (w.wire_id.as_str(), w)).collect();
    let all_ids: BTreeSet<&str> = wires_a.keys().chain(wires_b.keys()).copied().collect();
    for id in all_ids {
        match (wires_a.get(id), wires_b.get(id)) {
            (Some(wa), Some(wb)) => {
                if wa.label != wb.label
                    || !approx_opt_eq(wa.supplied_cut_length_mm, wb.supplied_cut_length_mm)
                    || wa.signal_name != wb.signal_name
                    || !approx_opt_eq(wa.gauge_mm2, wb.gauge_mm2)
                    || wa.color != wb.color
                {
                    differences.push(format!("wire metadata changed: {id}"));
                }
            }
            (Some(_), None) => differences.push(format!("wire removed: {id}")),
            (None, Some(_)) => differences.push(format!("wire added: {id}")),
            (None, None) => {}
        }
    }
    HarnessDimensionDiff {
        equal: differences.is_empty(),
        differences,
    }
}

/// Compares wire endpoint pairs and ordered route segment references
/// independently of physical geometry, wire metadata, or grouping.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_connectivity(
    a: &StepHarnessRecord,
    b: &StepHarnessRecord,
) -> HarnessDimensionDiff {
    let mut differences = Vec::new();
    let wires_a: BTreeMap<&str, &StepHarnessWire> =
        a.wires.iter().map(|w| (w.wire_id.as_str(), w)).collect();
    let wires_b: BTreeMap<&str, &StepHarnessWire> =
        b.wires.iter().map(|w| (w.wire_id.as_str(), w)).collect();
    let all_ids: BTreeSet<&str> = wires_a.keys().chain(wires_b.keys()).copied().collect();
    for id in all_ids {
        match (wires_a.get(id), wires_b.get(id)) {
            (Some(wa), Some(wb)) => {
                if wa.from != wb.from || wa.to != wb.to {
                    differences.push(format!(
                        "wire endpoints changed: {id} ({}->{} vs {}->{})",
                        wa.from.display(),
                        wa.to.display(),
                        wb.from.display(),
                        wb.to.display()
                    ));
                }
                if wa.route_segment_ids != wb.route_segment_ids {
                    differences.push(format!(
                        "wire route sequence changed: {id} ({:?} vs {:?})",
                        wa.route_segment_ids, wb.route_segment_ids
                    ));
                }
            }
            (Some(_), None) => differences.push(format!("wire connectivity removed: {id}")),
            (None, Some(_)) => differences.push(format!("wire connectivity added: {id}")),
            (None, None) => {}
        }
    }
    HarnessDimensionDiff {
        equal: differences.is_empty(),
        differences,
    }
}

/// Compares harness groupings (bundles, assemblies, sleeves, protections,
/// clamps, clips) and their sorted member sets independently of other dimensions.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_grouping(
    a: &StepHarnessRecord,
    b: &StepHarnessRecord,
) -> HarnessDimensionDiff {
    let mut differences = Vec::new();
    let groups_a: BTreeMap<&str, &StepHarnessGrouping> = a
        .groupings
        .iter()
        .map(|g| (g.group_id.as_str(), g))
        .collect();
    let groups_b: BTreeMap<&str, &StepHarnessGrouping> = b
        .groupings
        .iter()
        .map(|g| (g.group_id.as_str(), g))
        .collect();
    let all_ids: BTreeSet<&str> = groups_a.keys().chain(groups_b.keys()).copied().collect();
    for id in all_ids {
        match (groups_a.get(id), groups_b.get(id)) {
            (Some(ga), Some(gb)) => {
                let mut sa = (*ga).clone();
                let mut sb = (*gb).clone();
                sa.member_segment_ids.sort();
                sa.member_wire_ids.sort();
                sa.member_occurrence_ids.sort();
                sb.member_segment_ids.sort();
                sb.member_wire_ids.sort();
                sb.member_occurrence_ids.sort();
                if sa != sb {
                    differences.push(format!("grouping changed: {id}"));
                }
            }
            (Some(_), None) => differences.push(format!("grouping removed: {id}")),
            (None, Some(_)) => differences.push(format!("grouping added: {id}")),
            (None, None) => {}
        }
    }
    HarnessDimensionDiff {
        equal: differences.is_empty(),
        differences,
    }
}

/// Compares physical geometry, wire list, connectivity, and grouping separately.
#[cfg(test)]
#[must_use]
pub(crate) fn compare_harness(a: &StepHarnessRecord, b: &StepHarnessRecord) -> HarnessComparison {
    HarnessComparison {
        physical_geometry: compare_physical_geometry(a, b),
        wire_list: compare_wire_list(a, b),
        connectivity: compare_connectivity(a, b),
        grouping: compare_grouping(a, b),
    }
}
