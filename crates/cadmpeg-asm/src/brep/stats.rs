// SPDX-License-Identifier: Apache-2.0
//! Loss counts retained from ASM B-rep admission.

use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{btree_map::Entry, BTreeMap};

/// Loss kind for an omitted tolerant-coedge use curve with decreasing endpoints.
pub(crate) const INVALID_USE_CURVE_INTERVAL: &str = "tcoedge-use-curve-invalid-interval";

/// Loss kind for a tolerant coedge of save format 213 or 215, whose extension layout
/// is unsettled: the decoder reads no extension field and keeps the parameter
/// interval.
pub(crate) const TCOEDGE_EXTENSION_UNSETTLED: &str = "tcoedge-extension-unsettled";

/// Loss kind for a tolerant coedge whose extension fields are not read because
/// its save format states no settled layout or the stored fields do not match
/// it: the decoder keeps the parameter interval and reports the tail.
pub(crate) const TCOEDGE_EXTENSION_TAIL_UNREAD: &str = "tcoedge-extension-tail-unread";

/// Loss kind for a tolerant edge whose tolerance is not positive and finite.
pub(crate) const TEDGE_TOLERANCE_UNRESOLVED: &str = "tedge-tolerance-unresolved";

/// Loss kind for a surface construction that is not typed and whose solved
/// cache is read.
pub(crate) const CACHED_SURFACE_UNTYPED: &str = "cached-procedural-surface-untyped";

/// Loss kind for a blend construction that is read without its native fields.
pub(crate) const SURFACE_FIELDS_UNPROJECTED: &str = "procedural-surface-fields-unprojected";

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

    /// Each plain count and each count by kind, with the same one of `other`.
    fn counts<'a>(
        &'a mut self,
        other: &'a Self,
    ) -> ([(&'a mut usize, usize); 5], [KindCounts<'a>; 5]) {
        // The pattern names every field, so that no new count is left out.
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
            ],
        )
    }

    /// Add the counts of `other`.
    pub(super) fn merge(&mut self, other: &Self) {
        let (plain, by_kind) = self.counts(other);
        for (total, count) in plain {
            *total += count;
        }
        for (totals, counts) in by_kind {
            for (kind, count) in counts {
                *totals.entry(kind.clone()).or_default() += count;
            }
        }
    }

    /// Take away the counts of `other`, which were added before. A kind with
    /// no count left has no entry.
    pub(super) fn remove(&mut self, other: &Self) {
        let (plain, by_kind) = self.counts(other);
        for (total, count) in plain {
            *total -= count;
        }
        for (totals, counts) in by_kind {
            for (kind, count) in counts {
                if let Entry::Occupied(mut entry) = totals.entry(kind.clone()) {
                    if *entry.get() <= *count {
                        entry.remove();
                    } else {
                        *entry.get_mut() -= count;
                    }
                }
            }
        }
    }
}

/// One count by kind, and the same count of the statistics that change it.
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
        let mut wire = serializer.serialize_struct("Stats", 15)?;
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
        wire.end()
    }
}
impl<'de> Deserialize<'de> for Stats {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = StatsWire::deserialize(deserializer)?;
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
                return Err(serde::de::Error::custom(format!(
                    "{field} must equal the sum of {map_field}"
                )));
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Stats;

    /// One stats document whose `missing_face_surface_kinds` map is `kinds`.
    fn document(kinds: &str) -> String {
        format!(
            "{{\"missing_face_surfaces\":3,\
             \"missing_face_surface_kinds\":{kinds},\
             \"unknown_surface_faces\":0,\"unknown_surface_kinds\":{{}},\
             \"mesh_surface_faces\":0,\"nurbs_surfaces\":0,\"nurbs_curves\":0,\
             \"procedural_curve_edges\":0,\"procedural_curve_kinds\":{{}},\
             \"undecoded_pcurve_refs\":0,\"undecoded_pcurve_kinds\":{{}},\
             \"partial_procedural_supports\":0,\"helix_axes_assumed\":0,\
             \"other_records\":0,\"other_record_kinds\":{{}}}}"
        )
    }

    /// A restated kind key is refused by name while the map is read. The sum
    /// check that follows sees only the map the document states, so a count
    /// lost to a duplicate key cannot balance the total it belongs to: the
    /// restated document below sums to the stated total and is still refused.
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
