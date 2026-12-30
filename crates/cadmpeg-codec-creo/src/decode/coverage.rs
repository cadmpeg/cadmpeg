// SPDX-License-Identifier: Apache-2.0
//! Surface, curve, sketch-segment, and design-constraint transfer coverage.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet};

use crate::decode::section::relation::{SectionRelation, SectionRelationKind};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};

use crate::container::ContainerScan;

use super::feature_history::link::surface_kind_for_geometry;

fn charged_map_entry<K: Ord, V: Default>(map: &mut BTreeMap<K, V>, key: K) -> &mut V {
    match map.entry(key) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => entry.insert(V::default()),
    }
}

pub(super) fn source_section(scan: &ContainerScan, offset: usize) -> String {
    source_section_ref(scan, offset).to_owned()
}

pub(super) fn source_section_ref<'a>(scan: &'a ContainerScan<'_>, offset: usize) -> &'a str {
    scan.framing
        .sections
        .iter()
        .find(|section| section.contains(offset))
        .map_or_else(
            || {
                if matches!(
                    scan.framing.layout,
                    crate::container::Layout::LegacyAscii(_)
                ) {
                    "legacy_ascii"
                } else {
                    "unknown"
                }
            },
            |section| section.name(),
        )
}

const SURFACE_FAMILY_NAMES: [&str; 8] = [
    "plane",
    "cylinder",
    "cone",
    "torus_or_sphere",
    "spline",
    "fillet",
    "extrusion",
    "revolution",
];

pub(super) fn surface_family(kind: crate::surface::SurfaceKind) -> &'static str {
    SURFACE_FAMILY_NAMES[surface_family_index(kind)]
}

pub(super) const SURFACE_KINDS: [crate::surface::SurfaceKind; 8] = [
    crate::surface::SurfaceKind::Plane,
    crate::surface::SurfaceKind::Cylinder,
    crate::surface::SurfaceKind::Cone,
    crate::surface::SurfaceKind::TorusOrSphere,
    crate::surface::SurfaceKind::Spline,
    crate::surface::SurfaceKind::Fillet,
    crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
    crate::surface::SurfaceKind::Revolution,
];

const fn surface_family_index(kind: crate::surface::SurfaceKind) -> usize {
    match kind {
        crate::surface::SurfaceKind::Plane => 0,
        crate::surface::SurfaceKind::Cylinder => 1,
        crate::surface::SurfaceKind::Cone => 2,
        crate::surface::SurfaceKind::TorusOrSphere => 3,
        crate::surface::SurfaceKind::Spline => 4,
        crate::surface::SurfaceKind::Fillet => 5,
        crate::surface::SurfaceKind::Extrusion(_) => 6,
        crate::surface::SurfaceKind::Revolution => 7,
    }
}

/// The row ids that a report names because no single carrier stands for them.
#[derive(Default)]
pub(super) struct UntransferredRows {
    by_kind: BTreeMap<String, Vec<u32>>,
    /// The ids that more than one row uses.
    pub(super) ambiguous: Vec<String>,
}

impl UntransferredRows {
    fn new(rows: impl Iterator<Item = u32>, unique: &BTreeSet<u32>) -> Self {
        let repeated = rows
            .filter(|id| !unique.contains(id))
            .collect::<BTreeSet<_>>();
        Self {
            by_kind: BTreeMap::new(),
            ambiguous: repeated.iter().map(ToString::to_string).collect(),
        }
    }

    fn push(&mut self, kind: String, id: u32) {
        charged_map_entry(&mut self.by_kind, kind).push(id);
    }

    /// One name for each kind of row, with the ids of its rows.
    pub(super) fn untransferred(&self) -> Vec<String> {
        let kinds = self.by_kind.iter();
        kinds.map(|(kind, ids)| format!("{kind} {ids:?}")).collect()
    }
}

#[derive(Default)]
pub(in crate::decode) struct SurfaceTransferCoverage {
    unique_rows: usize,
    transferred_rows: usize,
    retained_unknown_rows: usize,
    ambiguous_rows: usize,
    by_family: [(usize, usize); 8],
    unknown_by_family: [usize; 8],
    pub(super) names: UntransferredRows,
}

impl SurfaceTransferCoverage {
    pub(super) fn unique_rows(&self) -> usize {
        self.unique_rows
    }

    pub(super) fn transferred_rows(&self) -> usize {
        self.transferred_rows
    }

    pub(super) fn retained_unknown_rows(&self) -> usize {
        self.retained_unknown_rows
    }

    pub(super) fn ambiguous_rows(&self) -> usize {
        self.ambiguous_rows
    }

    fn record_ambiguous_rows(&mut self, count: usize) -> Result<(), CodecError> {
        self.ambiguous_rows = self
            .ambiguous_rows
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("ambiguous surface row count overflows usize"))?;
        Ok(())
    }

    pub(super) fn family(&self, kind: crate::surface::SurfaceKind) -> (usize, usize) {
        self.by_family[surface_family_index(kind)]
    }

    pub(super) fn unknown_family(&self, kind: crate::surface::SurfaceKind) -> usize {
        self.unknown_by_family[surface_family_index(kind)]
    }

    fn record_source_row(&mut self, kind: crate::surface::SurfaceKind) -> Result<(), CodecError> {
        self.unique_rows = self
            .unique_rows
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("unique surface row count overflows usize"))?;
        let slot = &mut self.by_family[surface_family_index(kind)].0;
        *slot = slot
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("surface family row count overflows usize"))?;
        Ok(())
    }

    fn record_transferred_row(
        &mut self,
        kind: crate::surface::SurfaceKind,
    ) -> Result<(), CodecError> {
        self.transferred_rows = self.transferred_rows.checked_add(1).ok_or_else(|| {
            CodecError::malformed("transferred surface row count overflows usize")
        })?;
        let slot = &mut self.by_family[surface_family_index(kind)].1;
        *slot = slot.checked_add(1).ok_or_else(|| {
            CodecError::malformed("transferred surface family count overflows usize")
        })?;
        Ok(())
    }

    fn record_retained_unknown_row(
        &mut self,
        kind: crate::surface::SurfaceKind,
    ) -> Result<(), CodecError> {
        self.retained_unknown_rows =
            self.retained_unknown_rows.checked_add(1).ok_or_else(|| {
                CodecError::malformed("retained unknown surface row count overflows usize")
            })?;
        let slot = &mut self.unknown_by_family[surface_family_index(kind)];
        *slot = slot
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("unknown surface family count overflows usize"))?;
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::decode) struct CurveTransferCoverage {
    unique_rows: usize,
    transferred_rows: usize,
    retained_unknown_rows: usize,
    ambiguous_rows: usize,
    by_type: BTreeMap<u8, (usize, usize)>,
    unknown_by_type: BTreeMap<u8, usize>,
    pub(super) names: UntransferredRows,
}

impl CurveTransferCoverage {
    pub(super) fn unique_rows(&self) -> usize {
        self.unique_rows
    }

    pub(super) fn transferred_rows(&self) -> usize {
        self.transferred_rows
    }

    pub(super) fn retained_unknown_rows(&self) -> usize {
        self.retained_unknown_rows
    }

    pub(super) fn ambiguous_rows(&self) -> usize {
        self.ambiguous_rows
    }

    fn record_ambiguous_rows(&mut self, count: usize) -> Result<(), CodecError> {
        self.ambiguous_rows = self
            .ambiguous_rows
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("ambiguous curve row count overflows usize"))?;
        Ok(())
    }

    fn record_source_row(&mut self, type_byte: u8) -> Result<(), CodecError> {
        self.unique_rows = self
            .unique_rows
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("unique curve row count overflows usize"))?;
        let slot = &mut charged_map_entry(&mut self.by_type, type_byte).0;
        *slot = slot
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("curve type row count overflows usize"))?;
        charged_map_entry(&mut self.unknown_by_type, type_byte);
        Ok(())
    }

    fn record_transferred_row(&mut self, type_byte: u8) -> Result<(), CodecError> {
        self.transferred_rows = self
            .transferred_rows
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("transferred curve row count overflows usize"))?;
        let slot = &mut charged_map_entry(&mut self.by_type, type_byte).1;
        *slot = slot
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("transferred curve type count overflows usize"))?;
        Ok(())
    }

    fn record_retained_unknown_row(&mut self, type_byte: u8) -> Result<(), CodecError> {
        self.retained_unknown_rows =
            self.retained_unknown_rows.checked_add(1).ok_or_else(|| {
                CodecError::malformed("retained unknown curve row count overflows usize")
            })?;
        let slot = charged_map_entry(&mut self.unknown_by_type, type_byte);
        *slot = slot
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("unknown curve type count overflows usize"))?;
        Ok(())
    }

    pub(super) fn by_type(&self) -> &BTreeMap<u8, (usize, usize)> {
        &self.by_type
    }

    pub(super) fn unknown_by_type(&self) -> &BTreeMap<u8, usize> {
        &self.unknown_by_type
    }
}

#[derive(Default)]
pub(super) struct SketchSegmentTransferCoverage {
    decoded_rows: usize,
    resolved_geometry: usize,
    missing_rows: usize,
    by_family: [Option<(usize, usize)>; 9],
}

impl SketchSegmentTransferCoverage {
    pub(super) fn record_table_rows(
        &mut self,
        decoded: usize,
        expected: usize,
    ) -> Result<(), CodecError> {
        let missing = expected.checked_sub(decoded).ok_or_else(|| {
            CodecError::malformed("decoded sketch rows exceed the declared count")
        })?;
        self.decoded_rows = self
            .decoded_rows
            .checked_add(decoded)
            .ok_or_else(|| CodecError::malformed("decoded sketch row count exceeds usize"))?;
        self.missing_rows = self
            .missing_rows
            .checked_add(missing)
            .ok_or_else(|| CodecError::malformed("missing sketch row count exceeds usize"))?;
        Ok(())
    }

    pub(super) fn record_family_rows(
        &mut self,
        family: crate::coverage::SketchSegmentFamily,
        count: usize,
    ) {
        let slot = &mut self.family_mut(family).0;
        if let Some(next) = slot.checked_add(count) {
            *slot = next;
        }
    }

    pub(super) fn record_resolved_geometry(&mut self, count: usize) {
        if let Some(next) = self.resolved_geometry.checked_add(count) {
            self.resolved_geometry = next;
        }
    }

    pub(super) fn record_family_resolution(
        &mut self,
        family: crate::coverage::SketchSegmentFamily,
        count: usize,
    ) {
        let slot = &mut self.family_mut(family).1;
        if let Some(next) = slot.checked_add(count) {
            *slot = next;
        }
    }

    pub(super) fn decoded_rows(&self) -> usize {
        self.decoded_rows
    }

    pub(super) fn resolved_geometry(&self) -> usize {
        self.resolved_geometry
    }

    pub(super) fn missing_rows(&self) -> usize {
        self.missing_rows
    }

    pub(super) fn families(
        &self,
    ) -> impl Iterator<Item = (crate::coverage::SketchSegmentFamily, (usize, usize))> + '_ {
        crate::coverage::SketchSegmentFamily::ALL
            .into_iter()
            .zip(self.by_family)
            .filter_map(|(family, counts)| counts.map(|counts| (family, counts)))
    }

    fn family_mut(&mut self, family: crate::coverage::SketchSegmentFamily) -> &mut (usize, usize) {
        self.by_family[family.index()].get_or_insert((0, 0))
    }
}

#[derive(Default)]
pub(in crate::decode) struct DesignConstraintTransferCoverage {
    pub(super) transferred: usize,
    pub(super) native: usize,
    pub(super) active: usize,
    pub(super) active_native: usize,
    pub(super) native_by_kind: BTreeMap<u32, usize>,
    pub(super) active_native_by_kind: BTreeMap<u32, usize>,
    active_native_by_sketch: BTreeMap<String, BTreeMap<String, usize>>,
}

impl DesignConstraintTransferCoverage {
    /// One name for each sketch with active native constraints, with their
    /// count by type.
    pub(super) fn active_native_names(&self) -> Vec<String> {
        let sketches = self.active_native_by_sketch.iter();
        sketches
            .map(|(sketch, kinds)| {
                let kinds = kinds
                    .iter()
                    .map(|(kind, count)| format!("type {kind}={count}"));
                format!("{sketch} ({})", kinds.collect::<Vec<_>>().join(", "))
            })
            .collect()
    }

    pub(super) fn typed(&self) -> Result<usize, CodecError> {
        self.transferred.checked_sub(self.native).ok_or_else(|| {
            CodecError::malformed("native constraint count exceeds transferred count")
        })
    }

    pub(super) fn active_typed(&self) -> Result<usize, CodecError> {
        self.active.checked_sub(self.active_native).ok_or_else(|| {
            CodecError::malformed("native constraint count exceeds transferred count")
        })
    }
}

pub(super) fn design_constraint_transfer_coverage<'a>(
    relations: impl IntoIterator<Item = &'a SectionRelation>,
    id_marker: &str,
    native_kind_prefix: &str,
) -> DesignConstraintTransferCoverage {
    let mut coverage = DesignConstraintTransferCoverage::default();
    for constraint in relations {
        let Some((sketch, _)) = constraint.id.as_str().split_once(id_marker) else {
            continue;
        };
        if let Some(next) = coverage.transferred.checked_add(1) {
            coverage.transferred = next;
        }
        let native_kind_text = match &constraint.kind {
            SectionRelationKind::Native { native_kind, .. } => {
                native_kind.as_str().strip_prefix(native_kind_prefix)
            }
            _ => None,
        };
        let native_kind = native_kind_text.and_then(|kind| kind.parse().ok());
        if native_kind_text.is_some() {
            if let Some(next) = coverage.native.checked_add(1) {
                coverage.native = next;
            }
        }
        if let Some(native_kind) = native_kind {
            let slot = charged_map_entry(&mut coverage.native_by_kind, native_kind);
            if let Some(next) = slot.checked_add(1) {
                *slot = next;
            }
            if constraint.active == Some(true) {
                let slot = charged_map_entry(&mut coverage.active_native_by_kind, native_kind);
                if let Some(next) = slot.checked_add(1) {
                    *slot = next;
                }
            }
        }
        if constraint.active == Some(true) {
            if let Some(next) = coverage.active.checked_add(1) {
                coverage.active = next;
            }
            if let Some(kind) = native_kind_text {
                if let Some(next) = coverage.active_native.checked_add(1) {
                    coverage.active_native = next;
                }
                let sketch = sketch.replace("sketch_constraint#", "sketch#");
                let kinds = charged_map_entry(&mut coverage.active_native_by_sketch, sketch);
                let slot = charged_map_entry(kinds, kind.to_owned());
                if let Some(next) = slot.checked_add(1) {
                    *slot = next;
                }
            }
        }
    }
    coverage
}

pub(super) fn curve_transfer_coverage(
    rows: &[crate::curve::CurveTopologyRow],
    curves: &[Curve],
) -> Result<CurveTransferCoverage, CodecError> {
    let unique_rows = crate::identity::uniquely_identified_rows(rows, |row| row.id);
    let mut transferred_ids = BTreeSet::new();
    for id in curves
        .iter()
        .filter(|curve| {
            !matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        })
        .filter_map(|curve| {
            curve
                .source_object
                .as_ref()
                .filter(|source| source.format == cadmpeg_ir::codec_id!("creo"))?
                .object_id
                .as_str()
                .strip_prefix("VisibGeom:")?
                .parse::<u32>()
                .ok()
        })
    {
        transferred_ids.insert(id);
    }
    let mut unknown_ids = BTreeSet::new();
    for id in curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        })
        .filter_map(|curve| {
            curve
                .source_object
                .as_ref()
                .filter(|source| source.format == cadmpeg_ir::codec_id!("creo"))?
                .object_id
                .as_str()
                .strip_prefix("VisibGeom:")?
                .parse::<u32>()
                .ok()
        })
    {
        unknown_ids.insert(id);
    }
    let mut coverage = CurveTransferCoverage::default();
    coverage.record_ambiguous_rows(
        rows.len()
            .checked_sub(unique_rows.len())
            .ok_or_else(|| CodecError::malformed("unique row count exceeds source row count"))?,
    )?;
    let unique_ids = unique_rows.iter().map(|row| row.id).collect();
    coverage.names = UntransferredRows::new(rows.iter().map(|row| row.id), &unique_ids);
    for row in unique_rows {
        coverage.record_source_row(row.type_byte)?;
        if transferred_ids.contains(&row.id) {
            coverage.record_transferred_row(row.type_byte)?;
        } else {
            let kind = format!("type 0x{:02x}", row.type_byte);
            coverage.names.push(kind, row.id);
        }
        if unknown_ids.contains(&row.id) {
            coverage.record_retained_unknown_row(row.type_byte)?;
        }
    }
    Ok(coverage)
}

pub(super) fn surface_transfer_coverage(
    rows: &[crate::surface::SurfaceRow],
    surfaces: &[Surface],
    procedural_surfaces: &[ProceduralSurface],
) -> Result<SurfaceTransferCoverage, CodecError> {
    let unique_rows = crate::identity::uniquely_identified_rows(rows, |row| row.id);
    let mut extrusion_constructions = BTreeSet::new();
    for id in procedural_surfaces
        .iter()
        .filter(|procedural| {
            matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::Extrusion(_)
                    | ProceduralSurfaceDefinition::Ruled { .. }
            )
        })
        .map(|procedural| &procedural.id)
    {
        extrusion_constructions.insert(id);
    }
    let mut extrusion_surfaces = BTreeSet::new();
    for id in surfaces
        .iter()
        .filter(|surface| {
            surface
                .geometry
                .procedural_construction()
                .is_some_and(|id| extrusion_constructions.contains(id))
        })
        .map(|surface| &surface.id)
    {
        extrusion_surfaces.insert(id);
    }
    let mut transferred = BTreeMap::<u32, Vec<crate::surface::SurfaceKind>>::new();
    for surface in surfaces {
        let Some(id) = surface
            .source_object
            .as_ref()
            .filter(|source| source.format == cadmpeg_ir::codec_id!("creo"))
            .and_then(|source| source.object_id.as_str().strip_prefix("VisibGeom:"))
            .and_then(|id| id.parse::<u32>().ok())
        else {
            continue;
        };
        let solved_kind = surface_kind_for_geometry(&surface.geometry);
        let extra = extrusion_surfaces.contains(&surface.id).then_some(
            crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
        );
        if solved_kind.is_none() && extra.is_none() {
            continue;
        }
        transferred
            .entry(id)
            .or_default()
            .extend([solved_kind, extra].into_iter().flatten());
    }
    let mut unknown_ids = BTreeSet::new();
    for id in surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .filter_map(|surface| {
            surface
                .source_object
                .as_ref()
                .filter(|source| source.format == cadmpeg_ir::codec_id!("creo"))?
                .object_id
                .as_str()
                .strip_prefix("VisibGeom:")?
                .parse::<u32>()
                .ok()
        })
    {
        unknown_ids.insert(id);
    }
    let mut coverage = SurfaceTransferCoverage::default();
    coverage.record_ambiguous_rows(
        rows.len()
            .checked_sub(unique_rows.len())
            .ok_or_else(|| CodecError::malformed("unique row count exceeds source row count"))?,
    )?;
    let unique_ids = unique_rows.iter().map(|row| row.id).collect();
    coverage.names = UntransferredRows::new(rows.iter().map(|row| row.id), &unique_ids);
    for row in unique_rows {
        coverage.record_source_row(row.kind)?;
        if transferred.get(&row.id).is_some_and(|kinds| {
            kinds.iter().any(|kind| {
                kind.same_family(row.kind)
                    || (matches!(
                        row.kind,
                        crate::surface::SurfaceKind::Fillet
                            | crate::surface::SurfaceKind::Revolution
                            | crate::surface::SurfaceKind::Extrusion(_)
                    ) && *kind == crate::surface::SurfaceKind::Spline)
            })
        }) {
            coverage.record_transferred_row(row.kind)?;
        } else {
            coverage
                .names
                .push(surface_family(row.kind).to_owned(), row.id);
        }
        if unknown_ids.contains(&row.id) {
            coverage.record_retained_unknown_row(row.kind)?;
        }
    }
    Ok(coverage)
}

pub(super) fn surface_variant(kind: crate::surface::SurfaceKind) -> Option<&'static str> {
    match kind {
        crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear) => {
            Some("ruled_surface")
        }
        crate::surface::SurfaceKind::Extrusion(
            crate::surface::ExtrusionVariant::TabulatedCylinder,
        ) => Some("tabulated_cylinder"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        curve_transfer_coverage, design_constraint_transfer_coverage, surface_transfer_coverage,
    };
    use crate::decode::section::relation::{SectionRelation, SectionRelationKind};
    use crate::surface::{ExtrusionVariant, PositionalFrame, SurfaceKind};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    #[test]
    fn a_curve_id_on_two_rows_is_named_apart_from_the_untransferred_rows() {
        let row = |id, offset| crate::curve::CurveTopologyRow {
            id,
            type_byte: 8,
            feature_id: 1,
            directions: [1, 0xf6],
            faces: [5, 6].map(std::num::NonZeroU32::new),
            next_edges: [id, id],
            offset,
        };
        let coverage =
            curve_transfer_coverage(&[row(7, 0), row(7, 20), row(9, 40)], &[]).expect("coverage");
        assert_eq!(coverage.names.ambiguous, ["7"]);
        assert_eq!(coverage.names.untransferred(), ["type 0x08 [9]"]);
    }

    #[test]
    fn active_native_constraints_are_named_by_their_sketch() {
        let relation = |id: &str, native_kind: &str, active| SectionRelation {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(id.to_owned())
                .expect("identity grammar"),
            kind: SectionRelationKind::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new(native_kind).expect("kind"),
                entities: Vec::new(),
                parameter: None,
                indexed: true,
            },
            active: Some(active),
        };
        let relations = [
            relation(
                "creo:featdefs:sketch_constraint#3:skamp:1",
                "creo:skamp:4",
                true,
            ),
            relation(
                "creo:featdefs:sketch_constraint#3:skamp:2",
                "creo:skamp:4",
                true,
            ),
            relation(
                "creo:featdefs:sketch_constraint#5:skamp:1",
                "creo:skamp:4",
                false,
            ),
            relation(
                "creo:featdefs:sketch_constraint#5:relation:1",
                "creo:relation:2",
                true,
            ),
        ];
        let coverage = design_constraint_transfer_coverage(&relations, ":skamp:", "creo:skamp:");
        assert_eq!(
            coverage.active_native_names(),
            ["creo:featdefs:sketch#3 (type 4=2)"]
        );
    }

    #[test]
    fn surface_transfer_coverage_counts_extrusion_transferred_as_nurbs() {
        let rows = vec![
            crate::test_support::surface_row(
                10,
                SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder),
                1,
                0,
            ),
            crate::test_support::surface_row(
                11,
                SurfaceKind::Extrusion(ExtrusionVariant::Linear),
                1,
                0,
            ),
        ];
        let frame =
            PositionalFrame::new([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).expect("frame");
        let directrix = crate::legacy_geometry::LegacyHermiteSpline {
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            tangents: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            params: vec![0.0, 1.0],
        };
        let patch = crate::decode::sweep::nurbs::legacy_tabulated_cylinder_nurbs_surface(
            frame,
            &directrix,
            [0.0, 1.0],
        )
        .expect("nurbs patch");
        let surfaces: Vec<_> = [10, 11]
            .into_iter()
            .map(|id| {
                let mut surface = crate::test_support::model_surface(
                    id,
                    SolvedSurfaceGeometry::Nurbs(patch.clone()),
                );
                surface.source_object = Some(cadmpeg_ir::SourceObjectAssociation::new(
                    cadmpeg_ir::codec_id!("creo"),
                    cadmpeg_core::text::NonBlankString::new(format!("VisibGeom:{id}"))
                        .expect("object id"),
                ));
                surface
            })
            .collect();
        assert!(matches!(
            surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));
        let coverage = surface_transfer_coverage(&rows, &surfaces, &[]).expect("coverage");
        assert_eq!(coverage.unique_rows(), 2);
        assert_eq!(coverage.transferred_rows(), 2);
    }
}
