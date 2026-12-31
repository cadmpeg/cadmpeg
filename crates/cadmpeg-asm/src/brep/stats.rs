// SPDX-License-Identifier: Apache-2.0
//! Loss counts retained from ASM B-rep admission.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::nurbs::proc_surface::{DecodedProceduralSurface, DroppedFields};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{btree_map::Entry, BTreeMap};

pub(crate) const INVALID_USE_CURVE_INTERVAL: &str = "tcoedge-use-curve-invalid-interval";

pub(crate) const TCOEDGE_EXTENSION_UNSETTLED: &str = "tcoedge-extension-unsettled";

pub(crate) const TCOEDGE_EXTENSION_TAIL_UNREAD: &str = "tcoedge-extension-tail-unread";

pub(crate) const TEDGE_TOLERANCE_UNRESOLVED: &str = "tedge-tolerance-unresolved";

pub(crate) const CACHED_SURFACE_UNTYPED: &str = "cached-procedural-surface-untyped";

pub(crate) fn cached_surface_kind(key: &str) -> Option<&str> {
    if key == CACHED_SURFACE_UNTYPED {
        Some("unresolved")
    } else {
        key.strip_prefix(CACHED_SURFACE_UNTYPED)?.strip_prefix(':')
    }
}

pub(super) fn count_cached_surface(
    stats: &mut Stats,
    record: &crate::sab::Record,
    table: &crate::nurbs::toks::SubtypeTable,
) {
    let kind = crate::nurbs::toks::construction_subtype_resolving_refs(&record.tokens, table);
    let kind = kind.as_deref().unwrap_or_else(|| record.head());
    super::count_kind(
        &mut stats.other_record_kinds,
        &format!("{CACHED_SURFACE_UNTYPED}:{kind}"),
    );
}

pub(crate) const SURFACE_FIELDS_UNPROJECTED: &str = "procedural-surface-fields-unprojected";

pub(crate) const INTERSECTION_WAY_ASSUMED: &str = "intersection-curve-way-assumed";
pub(crate) const SUPPORT_PCURVE_DROPPED: &str = "procedural-surface-support-pcurve-dropped";

/// Counts used to construct the B-rep loss report.
#[derive(Default, Clone)]
pub struct Stats {
    /// Omitted face counts by null/dangling surface-reference condition.
    pub missing_face_surface_kinds: std::collections::BTreeMap<String, usize>,
    /// Undecoded face-surface counts by owned native construction kind, or by
    /// record head when the record owns no construction subtype.
    pub unknown_surface_kinds: std::collections::BTreeMap<String, usize>,
    /// Faces whose surface record explicitly delegates shape to mesh attributes.
    pub mesh_surface_faces: usize,
    /// Spline surface records whose cached B-spline block was decoded into a
    /// NURBS carrier.
    pub nurbs_surfaces: usize,
    /// Procedural curve records whose cached 3D B-spline block was decoded into
    /// a NURBS carrier.
    pub nurbs_curves: usize,
    /// Undecoded edge-curve counts by full native record name.
    pub procedural_curve_kinds: std::collections::BTreeMap<String, usize>,
    /// Undecoded coedge-pcurve counts by full native record name.
    pub undecoded_pcurve_kinds: std::collections::BTreeMap<String, usize>,
    /// Procedural blends for which only one of two support families resolved.
    pub partial_procedural_supports: usize,
    /// Residual record or component counts by native kind.
    pub other_record_kinds: std::collections::BTreeMap<String, usize>,
    /// Unread source record counts by raw native record name (kept separate
    /// from synthetic keys in `other_record_kinds`).
    pub unread_record_kinds: std::collections::BTreeMap<String, usize>,
    /// Earlier records shadowed by duplicate record-table indices.
    pub duplicate_record_indices: usize,
    /// Inline pcurve records whose four trailing boolean flags were dropped
    /// when falling back to `PcurveMetadata::General`.
    pub pcurve_tail_flags_dropped: usize,
    /// Coedge pcurve uses whose edge interval fit neither sign on the pcurve
    /// domain and fell back to the whole pcurve domain.
    pub pcurve_interval_fallbacks: usize,
    /// Helix curves whose record stores the zero vector as its axis and whose
    /// axis is stated as the unit vector of the stored `major x minor`.
    pub helix_axes_assumed: usize,
}

impl Stats {
    /// Total count represented by `missing_face_surface_kinds`.
    #[must_use]
    pub fn missing_face_surfaces(&self) -> usize {
        self.missing_face_surface_kinds.values().sum()
    }

    /// Total count represented by `unknown_surface_kinds`.
    #[must_use]
    pub fn unknown_surface_faces(&self) -> usize {
        self.unknown_surface_kinds.values().sum()
    }

    /// Total count represented by `procedural_curve_kinds`.
    #[must_use]
    pub fn procedural_curve_edges(&self) -> usize {
        self.procedural_curve_kinds.values().sum()
    }

    /// Total count represented by `undecoded_pcurve_kinds`.
    #[must_use]
    pub fn undecoded_pcurve_refs(&self) -> usize {
        self.undecoded_pcurve_kinds.values().sum()
    }

    /// Total count represented by `other_record_kinds`.
    #[must_use]
    pub fn other_records(&self) -> usize {
        self.other_record_kinds.values().sum()
    }

    fn counts<'a>(
        &'a mut self,
        other: &'a Self,
    ) -> ([(&'a mut usize, usize); 8], [KindCounts<'a>; 6]) {
        let Self {
            missing_face_surface_kinds,
            unknown_surface_kinds,
            mesh_surface_faces,
            nurbs_surfaces,
            nurbs_curves,
            procedural_curve_kinds,
            undecoded_pcurve_kinds,
            partial_procedural_supports,
            other_record_kinds,
            unread_record_kinds,
            duplicate_record_indices,
            pcurve_tail_flags_dropped,
            pcurve_interval_fallbacks,
            helix_axes_assumed,
        } = self;
        (
            [
                (mesh_surface_faces, other.mesh_surface_faces),
                (nurbs_surfaces, other.nurbs_surfaces),
                (nurbs_curves, other.nurbs_curves),
                (
                    partial_procedural_supports,
                    other.partial_procedural_supports,
                ),
                (duplicate_record_indices, other.duplicate_record_indices),
                (pcurve_tail_flags_dropped, other.pcurve_tail_flags_dropped),
                (pcurve_interval_fallbacks, other.pcurve_interval_fallbacks),
                (helix_axes_assumed, other.helix_axes_assumed),
            ],
            [
                (
                    missing_face_surface_kinds,
                    &other.missing_face_surface_kinds,
                ),
                (unknown_surface_kinds, &other.unknown_surface_kinds),
                (procedural_curve_kinds, &other.procedural_curve_kinds),
                (undecoded_pcurve_kinds, &other.undecoded_pcurve_kinds),
                (other_record_kinds, &other.other_record_kinds),
                (unread_record_kinds, &other.unread_record_kinds),
            ],
        )
    }

    pub(crate) fn count_dropped_fields(&mut self, surface: &DecodedProceduralSurface) {
        if let Some(dropped) = surface.dropped() {
            let kind = match dropped {
                DroppedFields::Native => SURFACE_FIELDS_UNPROJECTED,
                DroppedFields::SupportPcurve => SUPPORT_PCURVE_DROPPED,
            };
            super::count_kind(&mut self.other_record_kinds, kind);
        }
    }

    pub(crate) fn record_pcurve_interval_fallback(&mut self, fell_back: bool) {
        if fell_back {
            if let Some(next) = self.pcurve_interval_fallbacks.checked_add(1) {
                self.pcurve_interval_fallbacks = next;
            }
        }
    }

    pub(crate) fn record_pcurve_tail_flags_dropped(&mut self, dropped: bool) {
        if dropped {
            if let Some(next) = self.pcurve_tail_flags_dropped.checked_add(1) {
                self.pcurve_tail_flags_dropped = next;
            }
        }
    }

    pub(super) fn merge(&mut self, other: &Self) {
        let (plain, by_kind) = self.counts(other);
        for (total, count) in plain {
            if let Some(next) = (*total).checked_add(count) {
                *total = next;
            }
        }
        for (totals, counts) in by_kind {
            for (kind, count) in counts {
                let entry = totals.entry(kind.clone()).or_default();
                if let Some(next) = (*entry).checked_add(*count) {
                    *entry = next;
                }
            }
        }
    }

    pub(super) fn remove(&mut self, other: &Self) {
        let (plain, by_kind) = self.counts(other);
        for (total, count) in plain {
            *total = if *total >= count {
                total.abs_diff(count)
            } else {
                0
            };
        }
        for (totals, counts) in by_kind {
            for (kind, count) in counts {
                if let Entry::Occupied(mut entry) = totals.entry(kind.clone()) {
                    if *entry.get() <= *count {
                        entry.remove();
                    } else {
                        let next = entry.get().abs_diff(*count);
                        *entry.get_mut() = next;
                    }
                }
            }
        }
    }
}

type KindCounts<'a> = (&'a mut BTreeMap<String, usize>, &'a BTreeMap<String, usize>);

/// Counts used to construct the B-rep loss report.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct StatsWire {
    /// Total count represented by `missing_face_surface_kinds`.
    missing_face_surfaces: usize,
    /// Omitted face counts by null/dangling surface-reference condition.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    missing_face_surface_kinds: std::collections::BTreeMap<String, usize>,
    /// Total count represented by `unknown_surface_kinds`.
    unknown_surface_faces: usize,
    /// Undecoded face-surface counts by owned native construction kind, or by
    /// record head when the record owns no construction subtype.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    unknown_surface_kinds: std::collections::BTreeMap<String, usize>,
    /// Faces whose surface record explicitly delegates shape to mesh attributes.
    mesh_surface_faces: usize,
    /// Spline surface records whose cached B-spline block was decoded into a
    /// NURBS carrier.
    nurbs_surfaces: usize,
    /// Procedural curve records whose cached 3D B-spline block was decoded into
    /// a NURBS carrier.
    nurbs_curves: usize,
    /// Total count represented by `procedural_curve_kinds`.
    procedural_curve_edges: usize,
    /// Undecoded edge-curve counts by full native record name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    procedural_curve_kinds: std::collections::BTreeMap<String, usize>,
    /// Total count represented by `undecoded_pcurve_kinds`.
    undecoded_pcurve_refs: usize,
    /// Undecoded coedge-pcurve counts by full native record name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    undecoded_pcurve_kinds: std::collections::BTreeMap<String, usize>,
    /// Procedural blends for which only one of two support families resolved.
    partial_procedural_supports: usize,
    /// Helix curves whose record stores the zero vector as its axis and whose
    /// axis is stated as the unit vector of the stored `major x minor`.
    helix_axes_assumed: usize,
    /// Total count represented by `other_record_kinds`.
    other_records: usize,
    /// Residual record or component counts by native kind.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    other_record_kinds: std::collections::BTreeMap<String, usize>,
    /// Unread source record counts by raw native record name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "std::collections::BTreeMap<String, usize>")
    )]
    unread_record_kinds: std::collections::BTreeMap<String, usize>,
    /// Earlier records shadowed by duplicate record-table indices.
    #[serde(default)]
    duplicate_record_indices: usize,
    /// Inline pcurve records whose four trailing boolean flags were dropped.
    #[serde(default)]
    pcurve_tail_flags_dropped: usize,
    /// Coedge pcurve uses that fell back to the whole pcurve domain.
    #[serde(default)]
    pcurve_interval_fallbacks: usize,
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Stats {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Stats".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <StatsWire as schemars::JsonSchema>::json_schema(generator)
    }
}

impl Serialize for Stats {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let field_count = 16_usize
            .checked_add(usize::from(self.duplicate_record_indices > 0))
            .and_then(|n| n.checked_add(usize::from(self.pcurve_tail_flags_dropped > 0)))
            .and_then(|n| n.checked_add(usize::from(self.pcurve_interval_fallbacks > 0)))
            .ok_or_else(|| serde::ser::Error::custom("Stats field count overflow"))?;
        let mut wire = serializer.serialize_struct("Stats", field_count)?;
        wire.serialize_field("missing_face_surfaces", &self.missing_face_surfaces())?;
        wire.serialize_field(
            "missing_face_surface_kinds",
            &self.missing_face_surface_kinds,
        )?;
        wire.serialize_field("unknown_surface_faces", &self.unknown_surface_faces())?;
        wire.serialize_field("unknown_surface_kinds", &self.unknown_surface_kinds)?;
        wire.serialize_field("mesh_surface_faces", &self.mesh_surface_faces)?;
        wire.serialize_field("nurbs_surfaces", &self.nurbs_surfaces)?;
        wire.serialize_field("nurbs_curves", &self.nurbs_curves)?;
        wire.serialize_field("procedural_curve_edges", &self.procedural_curve_edges())?;
        wire.serialize_field("procedural_curve_kinds", &self.procedural_curve_kinds)?;
        wire.serialize_field("undecoded_pcurve_refs", &self.undecoded_pcurve_refs())?;
        wire.serialize_field("undecoded_pcurve_kinds", &self.undecoded_pcurve_kinds)?;
        wire.serialize_field(
            "partial_procedural_supports",
            &self.partial_procedural_supports,
        )?;
        wire.serialize_field("helix_axes_assumed", &self.helix_axes_assumed)?;
        wire.serialize_field("other_records", &self.other_records())?;
        wire.serialize_field("other_record_kinds", &self.other_record_kinds)?;
        wire.serialize_field("unread_record_kinds", &self.unread_record_kinds)?;
        if self.duplicate_record_indices > 0 {
            wire.serialize_field("duplicate_record_indices", &self.duplicate_record_indices)?;
        }
        if self.pcurve_tail_flags_dropped > 0 {
            wire.serialize_field("pcurve_tail_flags_dropped", &self.pcurve_tail_flags_dropped)?;
        }
        if self.pcurve_interval_fallbacks > 0 {
            wire.serialize_field("pcurve_interval_fallbacks", &self.pcurve_interval_fallbacks)?;
        }
        wire.end()
    }
}
impl<'de> Deserialize<'de> for Stats {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: StatsWire| {
            for (field, map_field, count, kinds) in [
                (
                    "missing_face_surfaces",
                    "missing_face_surface_kinds",
                    wire.missing_face_surfaces,
                    &wire.missing_face_surface_kinds,
                ),
                (
                    "unknown_surface_faces",
                    "unknown_surface_kinds",
                    wire.unknown_surface_faces,
                    &wire.unknown_surface_kinds,
                ),
                (
                    "procedural_curve_edges",
                    "procedural_curve_kinds",
                    wire.procedural_curve_edges,
                    &wire.procedural_curve_kinds,
                ),
                (
                    "undecoded_pcurve_refs",
                    "undecoded_pcurve_kinds",
                    wire.undecoded_pcurve_refs,
                    &wire.undecoded_pcurve_kinds,
                ),
                (
                    "other_records",
                    "other_record_kinds",
                    wire.other_records,
                    &wire.other_record_kinds,
                ),
            ] {
                if kinds
                    .values()
                    .try_fold(0_usize, |sum, value| sum.checked_add(*value))
                    != Some(count)
                {
                    return Err(format!("{field} must equal the sum of {map_field}"));
                }
            }
            Ok(Self {
                missing_face_surface_kinds: wire.missing_face_surface_kinds,
                unknown_surface_kinds: wire.unknown_surface_kinds,
                mesh_surface_faces: wire.mesh_surface_faces,
                nurbs_surfaces: wire.nurbs_surfaces,
                nurbs_curves: wire.nurbs_curves,
                procedural_curve_kinds: wire.procedural_curve_kinds,
                undecoded_pcurve_kinds: wire.undecoded_pcurve_kinds,
                partial_procedural_supports: wire.partial_procedural_supports,
                helix_axes_assumed: wire.helix_axes_assumed,
                other_record_kinds: wire.other_record_kinds,
                unread_record_kinds: wire.unread_record_kinds,
                duplicate_record_indices: wire.duplicate_record_indices,
                pcurve_tail_flags_dropped: wire.pcurve_tail_flags_dropped,
                pcurve_interval_fallbacks: wire.pcurve_interval_fallbacks,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Stats;

    fn document(kinds: &str) -> String {
        format!(
            "{{\"missing_face_surfaces\":3,\
             \"missing_face_surface_kinds\":{kinds},\
             \"unknown_surface_faces\":0,\"unknown_surface_kinds\":{{}},\
             \"mesh_surface_faces\":0,\"nurbs_surfaces\":0,\"nurbs_curves\":0,\
             \"procedural_curve_edges\":0,\"procedural_curve_kinds\":{{}},\
             \"undecoded_pcurve_refs\":0,\"undecoded_pcurve_kinds\":{{}},\
             \"partial_procedural_supports\":0,\"helix_axes_assumed\":0,\
             \"other_records\":0,\"other_record_kinds\":{{}},\
             \"unread_record_kinds\":{{}}}}"
        )
    }

    #[test]
    fn a_restated_stats_kind_key_is_refused_by_name() {
        let read: Stats = serde_json::from_str(&document("{\"cone\":1,\"plane\":2}"))
            .expect("distinct kind keys");
        assert_eq!(read.missing_face_surfaces(), 3);

        let Err(error) = serde_json::from_str::<Stats>(&document("{\"cone\":1,\"cone\":3}")) else {
            panic!("a restated kind key is refused")
        };
        let error = error.to_string();
        assert!(error.contains("cone"), "{error}");
    }
}
