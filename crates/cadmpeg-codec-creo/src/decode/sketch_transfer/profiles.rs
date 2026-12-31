// SPDX-License-Identifier: Apache-2.0
//! Resolved profile chains and solver-only section entities.

use super::super::sketch::radii::trim_segment_id;
use super::super::sketch::skamp::unique_decoded_section_segment;
use super::super::sketch_ids::sketch_entity_id;
use crate::decode::section::SectionUse;
use crate::decode::sketch_transfer::identity::{
    saved_section_entity_fallback_allowed, unique_opaque_section_entity,
};
use crate::decode::sketch_transfer::loci::{
    complete_section_skamps, section_degenerate_axis_line, section_saved_entity,
    section_skamp_active, unique_segment_row,
};
use crate::feature::definitions::{FeatureDefinition, FeatureRelationTable, FeatureSegmentKind};
use crate::feature::segment_rows::SegmentRow;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::regions::chains::{begun_by_least, chains, loops, Chain, Link};
use std::collections::{BTreeMap, BTreeSet};

/// The curves of a chain as uses of section entities. `row` gives the entity
/// of a chained row, and whether the row runs against that entity.
pub(in super::super) fn chain_uses(
    sketch: &SketchId,
    links: Vec<Link>,
    row: impl Fn(usize) -> (u32, bool),
) -> Option<Vec<SectionUse>> {
    links
        .into_iter()
        .map(|link| {
            let (external_id, against) = row(link.curve);
            Some(SectionUse {
                entity: sketch_entity_id(sketch, external_id)?,
                reversed: link.reversed ^ against,
            })
        })
        .collect()
}

pub(in super::super) fn resolved_profile_chains(
    definition: &FeatureDefinition,
    sketch: &SketchId,
    emitted: &BTreeSet<u32>,
) -> Vec<Vec<SectionUse>> {
    let Some(table) = &definition.trim_entities else {
        return resolved_segment_profile_chains(definition, sketch, emitted);
    };
    if !table.has_complete_bucket_frame() {
        return resolved_segment_profile_chains(definition, sketch, emitted);
    }
    if !table.has_unique_external_ids() {
        return Vec::new();
    }
    let rows = table
        .rows
        .iter()
        .filter_map(|row| {
            let id = trim_segment_id(definition, row)?;
            (!definition
                .segments
                .as_ref()
                .is_some_and(|table| table.rows.excludes_profile(id)))
            .then_some((id, row.vertices))
        })
        .collect::<Vec<_>>();
    let vertices = rows.iter().map(|row| row.1).collect::<Vec<_>>();
    chains(&vertices)
        .into_iter()
        .flat_map(|chain| match chain {
            Chain::Closed(links) => vec![begun_by_least(links, |row| rows[row].0)],
            Chain::Open(links) => vec![links],
            Chain::Branched(part) => {
                let ends = part.iter().map(|row| vertices[*row]).collect::<Vec<_>>();
                loops(&ends)
                    .closed
                    .into_iter()
                    .map(|mut links| {
                        for link in &mut links {
                            link.curve = part[link.curve];
                        }
                        begun_by_least(links, |row| rows[row].0)
                    })
                    .collect()
            }
        })
        .filter_map(|links| {
            links
                .iter()
                .all(|link| emitted.contains(&rows[link.curve].0))
                .then(|| chain_uses(sketch, links, |row| (rows[row].0, false)))?
        })
        .collect()
}

fn resolved_segment_profile_chains(
    definition: &FeatureDefinition,
    sketch: &SketchId,
    emitted: &BTreeSet<u32>,
) -> Vec<Vec<SectionUse>> {
    let Some(table) = definition
        .segments
        .as_ref()
        .filter(|table| table.is_complete())
    else {
        return Vec::new();
    };
    let rows = table
        .rows
        .ordinary()
        .filter(|segment| {
            emitted.contains(&segment.external_id)
                && !table.rows.excludes_profile(segment.external_id)
                && !section_degenerate_axis_line(definition, segment)
                && matches!(
                    segment.kind,
                    FeatureSegmentKind::Line(_) | FeatureSegmentKind::Arc(_)
                )
        })
        .collect::<Vec<_>>();
    let points = rows
        .iter()
        .map(|segment| {
            let [first, second] = segment.point_ids();
            [first.min(second), first.max(second)]
        })
        .collect::<Vec<_>>();
    loops(&points)
        .closed
        .into_iter()
        .filter_map(|links| {
            let links = begun_by_least(links, |row| rows[row].external_id);
            chain_uses(sketch, links, |row| {
                let segment = rows[row];
                let [first, second] = segment.point_ids();
                (segment.external_id, first > second)
            })
        })
        .collect()
}

pub(in super::super) fn solver_only_section_entities(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> BTreeMap<u32, usize> {
    let segment_ids: BTreeSet<u32> = definition
        .segments
        .iter()
        .flat_map(|table| table.rows.ids())
        .collect();
    let mut entities = BTreeMap::<u32, usize>::new();
    for (id, offset) in definition
        .relations
        .iter()
        .flat_map(FeatureRelationTable::skamps)
        .flat_map(|skamp| {
            skamp
                .items
                .iter()
                .map(move |item| (item.entity_id, skamp.offset))
        })
    {
        if segment_ids.contains(&id) {
            continue;
        }
        if let Some(first_offset) = entities.get_mut(&id) {
            *first_offset = (*first_offset).min(offset);
        } else {
            entities.insert(id, offset);
        }
    }
    entities
}

pub(in super::super) fn solver_only_section_entity_offset(
    definition: &crate::feature::definitions::FeatureDefinition,
    entity_id: u32,
) -> Option<usize> {
    if definition
        .segments
        .iter()
        .flat_map(|table| table.rows.ids())
        .any(|segment_id| segment_id == entity_id)
    {
        return None;
    }
    definition
        .relations
        .iter()
        .flat_map(FeatureRelationTable::skamps)
        .filter(|skamp| skamp.items.iter().any(|item| item.entity_id == entity_id))
        .map(|skamp| skamp.offset)
        .min()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum SectionEntityIncidenceFamily {
    Point,
    BoundedCurve,
    /// A bounded line or arc, as the target of a type-35 midpoint relation.
    LineOrArc,
    Line,
    Arc,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct IncidenceEvidence([bool; 6]);

impl IncidenceEvidence {
    fn slot(family: SectionEntityIncidenceFamily) -> usize {
        match family {
            SectionEntityIncidenceFamily::Point => 0,
            SectionEntityIncidenceFamily::BoundedCurve => 1,
            SectionEntityIncidenceFamily::LineOrArc => 2,
            SectionEntityIncidenceFamily::Line => 3,
            SectionEntityIncidenceFamily::Arc => 4,
            SectionEntityIncidenceFamily::Circular => 5,
        }
    }

    fn insert(&mut self, family: SectionEntityIncidenceFamily) {
        self.0[Self::slot(family)] = true;
    }

    fn remove(&mut self, family: SectionEntityIncidenceFamily) {
        self.0[Self::slot(family)] = false;
    }

    fn contains(self, family: SectionEntityIncidenceFamily) -> bool {
        self.0[Self::slot(family)]
    }

    pub(in super::super) fn len(self) -> usize {
        self.0.iter().filter(|present| **present).count()
    }

    fn iter(self) -> impl Iterator<Item = SectionEntityIncidenceFamily> {
        [
            SectionEntityIncidenceFamily::Point,
            SectionEntityIncidenceFamily::BoundedCurve,
            SectionEntityIncidenceFamily::LineOrArc,
            SectionEntityIncidenceFamily::Line,
            SectionEntityIncidenceFamily::Arc,
            SectionEntityIncidenceFamily::Circular,
        ]
        .into_iter()
        .filter(move |family| self.contains(*family))
    }
}

impl FromIterator<SectionEntityIncidenceFamily> for IncidenceEvidence {
    fn from_iter<T: IntoIterator<Item = SectionEntityIncidenceFamily>>(iter: T) -> Self {
        let mut evidence = Self::default();
        for family in iter {
            evidence.insert(family);
        }
        evidence
    }
}

/// Precomputed solver-only offsets, conic owners, and raw strict incidence
/// evidence for one sketch definition.
pub(in super::super) struct DefinitionIncidence {
    solver_only_offsets: BTreeMap<u32, usize>,
    conic_owners: BTreeSet<u32>,
    strict_raw: BTreeMap<u32, IncidenceEvidence>,
}

impl DefinitionIncidence {
    pub(in super::super) fn new(definition: &FeatureDefinition) -> Self {
        let solver_only_offsets = solver_only_section_entities(definition);
        let conic_owners: BTreeSet<u32> = definition
            .segments
            .iter()
            .flat_map(|segments| {
                segments.rows.conics().map(|row| row.external_id).chain(
                    segments
                        .rows
                        .opaque()
                        .filter(|row| row.kind == 58)
                        .map(|row| row.external_id),
                )
            })
            .collect();
        let mut strict_raw = BTreeMap::<u32, IncidenceEvidence>::new();
        for skamp in complete_section_skamps(definition) {
            if matches!(
                (skamp.kind, skamp.items.as_slice()),
                (1 | 2, [item]) if item.sense == 0
            ) {
                strict_raw
                    .entry(skamp.items[0].entity_id)
                    .or_default()
                    .insert(SectionEntityIncidenceFamily::Line);
            }
            for item in &skamp.items {
                if matches!(item.sense, 2 | 3) {
                    strict_raw
                        .entry(item.entity_id)
                        .or_default()
                        .insert(SectionEntityIncidenceFamily::BoundedCurve);
                }
                if item.sense == 4 {
                    strict_raw
                        .entry(item.entity_id)
                        .or_default()
                        .insert(SectionEntityIncidenceFamily::Circular);
                }
            }
            if let (5 | 7 | 8, [first, second]) = (skamp.kind, skamp.items.as_slice()) {
                if first.sense == 0 && second.sense == 0 {
                    for id in [first.entity_id, second.entity_id] {
                        if solver_only_offsets.contains_key(&id) {
                            strict_raw
                                .entry(id)
                                .or_default()
                                .insert(SectionEntityIncidenceFamily::Line);
                        }
                    }
                }
            }
            if section_skamp_active(skamp.status) {
                if let (6, [first, second]) = (skamp.kind, skamp.items.as_slice()) {
                    if first.sense == 0 && second.sense == 0 {
                        for id in [first.entity_id, second.entity_id] {
                            strict_raw
                                .entry(id)
                                .or_default()
                                .insert(SectionEntityIncidenceFamily::Circular);
                        }
                    }
                }
            }
        }
        Self {
            solver_only_offsets,
            conic_owners,
            strict_raw,
        }
    }

    pub(in super::super) fn solver_only_offsets(&self) -> &BTreeMap<u32, usize> {
        &self.solver_only_offsets
    }

    pub(in super::super) fn has_conic_owner(&self, entity_id: u32) -> bool {
        self.conic_owners.contains(&entity_id)
    }

    fn strict_raw(&self, entity_id: u32) -> IncidenceEvidence {
        if self.has_conic_owner(entity_id) {
            return IncidenceEvidence::default();
        }
        self.strict_raw.get(&entity_id).copied().unwrap_or_default()
    }

    fn strict(&self, entity_id: u32) -> IncidenceEvidence {
        let mut evidence = self.strict_raw(entity_id);
        normalize_section_incidence_curve_family_evidence(&mut evidence);
        evidence
    }

    fn evidence_with_solver_roles(
        &self,
        definition: &FeatureDefinition,
        entity_id: u32,
        solver_roles: SolverRoles,
    ) -> IncidenceEvidence {
        if self.has_conic_owner(entity_id) {
            return IncidenceEvidence::default();
        }
        let mut evidence = self.strict_raw(entity_id);
        let entity_is_target = self.solver_only_offsets.contains_key(&entity_id)
            || unique_opaque_section_entity(definition, entity_id);
        let extended_target = matches!(solver_roles, SolverRoles::Extended) && entity_is_target;
        let type_zero_target = matches!(
            solver_roles,
            SolverRoles::WithoutType35Target | SolverRoles::Extended
        ) && entity_is_target;
        if extended_target || type_zero_target {
            for skamp in complete_section_skamps(definition) {
                if extended_target {
                    if let (35, [first, second]) = (skamp.kind, skamp.items.as_slice()) {
                        let target_role =
                            |target: &crate::feature::definitions::FeatureSkampItem,
                             point: &crate::feature::definitions::FeatureSkampItem| {
                                target.entity_id == entity_id
                                    && target.sense == 0
                                    && !(point.sense == 4
                                        && matches!(
                                            unique_segment_row(definition, point.entity_id),
                                            Some(SegmentRow::CenteredLine(_))
                                        ))
                                    && section_skamp_has_proven_point_locus(
                                        definition, point, self,
                                    )
                            };
                        if target_role(first, second) || target_role(second, first) {
                            evidence.insert(SectionEntityIncidenceFamily::LineOrArc);
                        }
                    }
                }
                if type_zero_target {
                    if let (0, [first, second]) = (skamp.kind, skamp.items.as_slice()) {
                        let point_role =
                            |target: &crate::feature::definitions::FeatureSkampItem,
                             point: &crate::feature::definitions::FeatureSkampItem| {
                                target.entity_id == entity_id
                                    && target.sense == 0
                                    && section_skamp_has_proven_point_locus(
                                        definition, point, self,
                                    )
                            };
                        if point_role(first, second) || point_role(second, first) {
                            evidence.insert(SectionEntityIncidenceFamily::Point);
                        }
                    }
                }
            }
        }
        normalize_section_incidence_curve_family_evidence(&mut evidence);
        evidence
    }

    pub(in super::super) fn unique_family(
        &self,
        definition: &FeatureDefinition,
        entity_id: u32,
    ) -> Option<SectionEntityIncidenceFamily> {
        exactly_one(
            self.evidence_with_solver_roles(definition, entity_id, SolverRoles::Extended)
                .iter(),
        )
    }

    pub(in super::super) fn solver_only_family(
        &self,
        definition: &FeatureDefinition,
        entity_id: u32,
    ) -> Option<SectionEntityIncidenceFamily> {
        if !self.solver_only_offsets.contains_key(&entity_id) {
            return None;
        }
        let mut evidence =
            self.evidence_with_solver_roles(definition, entity_id, SolverRoles::Extended);
        if !evidence.contains(SectionEntityIncidenceFamily::Arc)
            && complete_section_skamps(definition).any(|skamp| {
                skamp
                    .items
                    .iter()
                    .any(|item| item.entity_id == entity_id && item.sense == 4)
            })
        {
            evidence.insert(SectionEntityIncidenceFamily::Circular);
            normalize_section_incidence_curve_family_evidence(&mut evidence);
        }
        if !evidence.contains(SectionEntityIncidenceFamily::Point) {
            let solver_only_point_from_midpoint = complete_section_skamps(definition).any(|skamp| {
                let (35, [first, second]) = (skamp.kind, skamp.items.as_slice()) else {
                    return false;
                };
                [(first, second), (second, first)]
                    .into_iter()
                    .filter(|(point, target)| {
                        point.sense == 0
                            && point.entity_id == entity_id
                            && target.sense == 0
                            && (unique_decoded_section_segment(definition, target.entity_id)
                                .is_some_and(|segment| {
                                    matches!(
                                        segment.kind,
                                        crate::feature::definitions::FeatureSegmentKind::Line(_)
                                            | crate::feature::definitions::FeatureSegmentKind::Arc(
                                                _
                                            )
                                    )
                                })
                                || (saved_section_entity_fallback_allowed(
                                    definition,
                                    target.entity_id,
                                ) && section_saved_entity(definition, target.entity_id).is_some_and(
                                    |saved| {
                                        matches!(
                                            saved,
                                            crate::feature::definitions::FeatureSavedEntity::Line(
                                                _
                                            ) | crate::feature::definitions::FeatureSavedEntity::Arc(
                                                _
                                            )
                                        )
                                    },
                                )))
                    })
                    .count()
                    == 1
            });
            if solver_only_point_from_midpoint {
                evidence.insert(SectionEntityIncidenceFamily::Point);
            }
        }
        let evidence = evidence.iter();
        cadmpeg_core::decode::exactly_one(evidence)
    }
}

fn section_skamp_has_proven_point_locus(
    definition: &crate::feature::definitions::FeatureDefinition,
    item: &crate::feature::definitions::FeatureSkampItem,
    incidence: &DefinitionIncidence,
) -> bool {
    if item.sense == 0 {
        return matches!(
            unique_segment_row(definition, item.entity_id),
            Some(SegmentRow::Point(_))
        ) || unique_decoded_section_segment(definition, item.entity_id).is_some_and(
            |segment| {
                matches!(
                    segment.kind,
                    crate::feature::definitions::FeatureSegmentKind::Point(_)
                ) && !section_degenerate_axis_line(definition, segment)
            },
        );
    }
    let solver_family = incidence.strict(item.entity_id);
    if solver_family.len() == 1
        && ((solver_family.contains(SectionEntityIncidenceFamily::BoundedCurve)
            || solver_family.contains(SectionEntityIncidenceFamily::Line)
            || solver_family.contains(SectionEntityIncidenceFamily::Arc))
            && matches!(item.sense, 2 | 3)
            || (solver_family.contains(SectionEntityIncidenceFamily::Arc)
                || solver_family.contains(SectionEntityIncidenceFamily::Circular))
                && matches!(item.sense, 2..=4))
    {
        return true;
    }
    if let Some(segment) = unique_decoded_section_segment(definition, item.entity_id) {
        return matches!(
            (segment.kind, item.sense),
            (
                crate::feature::definitions::FeatureSegmentKind::Line(_),
                2 | 3
            ) | (
                crate::feature::definitions::FeatureSegmentKind::Arc(_),
                2..=4
            )
        );
    }
    if let Some(row) = unique_segment_row(definition, item.entity_id) {
        match row {
            SegmentRow::CenteredLine(_) => return matches!(item.sense, 2..=4),
            SegmentRow::ReferenceLine(segment) => {
                return match item.sense {
                    2 => segment.point_ids[0].is_some(),
                    3 => segment.point_ids[1].is_some(),
                    _ => false,
                };
            }
            SegmentRow::BoundedCurve(_) => return matches!(item.sense, 2 | 3),
            SegmentRow::Circle(_) => return item.sense == 4,
            _ => {}
        }
    }
    if !saved_section_entity_fallback_allowed(definition, item.entity_id) {
        return false;
    }
    matches!(
        (section_saved_entity(definition, item.entity_id), item.sense),
        (
            Some(crate::feature::definitions::FeatureSavedEntity::Line(_)),
            2 | 3
        ) | (
            Some(crate::feature::definitions::FeatureSavedEntity::Arc(_)),
            2..=4
        ) | (
            Some(
                crate::feature::definitions::FeatureSavedEntity::Circle(_)
                    | crate::feature::definitions::FeatureSavedEntity::Conic(_),
            ),
            4,
        )
    )
}

#[derive(Clone, Copy)]
enum SolverRoles {
    WithoutType35Target,
    /// The strict roles, the type-zero point role and the type-35 target
    /// line-or-arc role.
    Extended,
}

pub(in super::super) fn unique_section_incidence_curve_family(
    definition: &crate::feature::definitions::FeatureDefinition,
    entity_id: u32,
) -> Option<SectionEntityIncidenceFamily> {
    DefinitionIncidence::new(definition).unique_family(definition, entity_id)
}

pub(in super::super) fn unique_section_incidence_curve_family_without_type35_target(
    definition: &crate::feature::definitions::FeatureDefinition,
    entity_id: u32,
) -> Option<SectionEntityIncidenceFamily> {
    exactly_one(
        DefinitionIncidence::new(definition)
            .evidence_with_solver_roles(definition, entity_id, SolverRoles::WithoutType35Target)
            .iter(),
    )
}

pub(in super::super) fn normalize_section_incidence_curve_family_evidence(
    evidence: &mut IncidenceEvidence,
) {
    if evidence.contains(SectionEntityIncidenceFamily::Line) {
        evidence.remove(SectionEntityIncidenceFamily::BoundedCurve);
        evidence.remove(SectionEntityIncidenceFamily::LineOrArc);
    } else if evidence.contains(SectionEntityIncidenceFamily::Circular)
        && (evidence.contains(SectionEntityIncidenceFamily::BoundedCurve)
            || evidence.contains(SectionEntityIncidenceFamily::LineOrArc))
    {
        evidence.remove(SectionEntityIncidenceFamily::BoundedCurve);
        evidence.remove(SectionEntityIncidenceFamily::LineOrArc);
        evidence.remove(SectionEntityIncidenceFamily::Circular);
        evidence.insert(SectionEntityIncidenceFamily::Arc);
    } else if evidence.contains(SectionEntityIncidenceFamily::LineOrArc) {
        evidence.remove(SectionEntityIncidenceFamily::BoundedCurve);
    }
}

pub(in super::super) fn solver_only_section_entity_family(
    definition: &crate::feature::definitions::FeatureDefinition,
    entity_id: u32,
) -> Option<SectionEntityIncidenceFamily> {
    DefinitionIncidence::new(definition).solver_only_family(definition, entity_id)
}

#[cfg(test)]
mod tests {
    use super::{
        resolved_profile_chains, solver_only_section_entity_family,
        unique_section_incidence_curve_family, SectionEntityIncidenceFamily,
    };
    use crate::decode::tests::opaque;
    use cadmpeg_test_support::ids::mint;

    fn single_trim_profile() -> crate::feature::definitions::FeatureDefinition {
        let mut definition = definition(201, false);
        definition.segments = None;
        definition.trim_entities = Some(crate::feature::definitions::FeatureTrimEntityTable {
            declared_count: None,
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: vec![crate::feature::definitions::FeatureTrimEntity {
                external_id: 42,
                mode: None,
                vertices: [1, 2],
                kind: crate::feature::definitions::TrimEntityKind::Line,
                offset: 42,
            }],
            solved_external_ids: vec![42],
            offset: 0,
        });
        definition
    }

    #[test]
    fn single_trim_profile_resolves_one_entity_use() {
        let definition = single_trim_profile();
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("creo:model:sketch#917");
        let emitted = std::collections::BTreeSet::from([42]);
        let profiles = resolved_profile_chains(&definition, &sketch, &emitted);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].len(), 1);
        assert_eq!(
            profiles[0][0].entity.as_str(),
            "creo:featdefs:sketch_entity#917:42"
        );
    }

    fn foreign_sketch() -> cadmpeg_ir::design::ids::SketchId {
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("creo:test:sketch#917");
        assert_eq!(super::sketch_entity_id(&sketch, 42), None);
        sketch
    }

    #[test]
    fn trim_row_without_an_entity_identity_ends_the_chain_walk() {
        let definition = single_trim_profile();
        let emitted = std::collections::BTreeSet::from([42]);
        let profiles = resolved_profile_chains(&definition, &foreign_sketch(), &emitted);
        assert!(profiles.is_empty());
    }

    #[test]
    fn segment_without_an_entity_identity_ends_the_chain_walk() {
        let definition = two_segment_profile();
        let emitted = std::collections::BTreeSet::from([10, 11]);
        let profiles = resolved_profile_chains(&definition, &foreign_sketch(), &emitted);
        assert!(profiles.is_empty());
    }

    fn two_segment_profile() -> crate::feature::definitions::FeatureDefinition {
        let mut definition = definition(201, false);
        let segment = |external_id| crate::feature::definitions::FeatureSegment {
            construction: false,
            kind: crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
            directions: [None; 3],
            center_id: None,
            arc_orientation: None,
            vertical_horizontal: None,
            radius_ref: None,
            radius2_ref: None,
            external_id,
            body: Vec::new(),
            offset: usize::try_from(external_id).expect("fixture index fits usize"),
        };
        definition.segments = Some(crate::test_support::segment_table(vec![
            segment(10),
            segment(11),
        ]));
        definition
    }

    #[test]
    fn two_segments_resolve_one_profile_chain() {
        let definition = two_segment_profile();
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("creo:model:sketch#917");
        let emitted = std::collections::BTreeSet::from([10, 11]);
        let profiles = resolved_profile_chains(&definition, &sketch, &emitted);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].len(), 2);
        assert_eq!(
            profiles[0][0].entity.as_str(),
            "creo:featdefs:sketch_entity#917:10"
        );
    }

    #[test]
    fn arc_profile_uses_reverse_only_against_stored_incidence() {
        let mut definition = two_segment_profile();
        definition
            .segments
            .as_mut()
            .expect("segments")
            .rows
            .edit_ordinary(|rows| {
                for segment in rows {
                    segment.kind = crate::feature::definitions::FeatureSegmentKind::Arc([1, 2]);
                    segment.arc_orientation = Some(0);
                }
            });
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("creo:model:sketch#917");
        let profiles = resolved_profile_chains(
            &definition,
            &sketch,
            &std::collections::BTreeSet::from([10, 11]),
        );
        let [profile] = profiles.as_slice() else {
            panic!("closed two-arc profile");
        };
        assert_eq!(
            profile
                .iter()
                .map(|entity| entity.reversed)
                .collect::<Vec<_>>(),
            [false, true]
        );
        assert!(resolved_profile_chains(
            &definition,
            &sketch,
            &std::collections::BTreeSet::from([10])
        )
        .is_empty());
        let mut trimmed = single_trim_profile();
        let mut arc = crate::test_support::feature_segment(
            crate::feature::definitions::FeatureSegmentKind::Arc([1, 2]),
            42,
            0,
        );
        arc.arc_orientation = Some(0);
        trimmed.segments = Some(crate::test_support::segment_table(vec![arc]));
        let profiles =
            resolved_profile_chains(&trimmed, &sketch, &std::collections::BTreeSet::from([42]));
        let [profile] = profiles.as_slice() else {
            panic!("trimmed arc use");
        };
        assert!(!profile.first().expect("arc use").reversed);
    }

    fn midpoint(target: u32, point: u32) -> crate::feature::definitions::FeatureSkamp {
        crate::feature::definitions::FeatureSkamp {
            id: target,
            kind: 35,
            flags: 0,
            status: 0,
            items: vec![
                crate::feature::definitions::FeatureSkampItem {
                    entity_id: target,
                    sense: 0,
                },
                crate::feature::definitions::FeatureSkampItem {
                    entity_id: point,
                    sense: 0,
                },
            ],
            offset: usize::try_from(target).expect("fixture index fits usize"),
        }
    }

    fn definition(
        target: u32,
        opaque_target: bool,
    ) -> crate::feature::definitions::FeatureDefinition {
        let opaque_rows: Vec<crate::feature::definitions::FeatureOpaqueSegment> =
            opaque_target.then(|| opaque(target)).into_iter().collect();
        let point_rows = vec![crate::feature::definitions::FeaturePointSegment {
            construction: false,
            point_id: 7,
            external_id: 7,
            offset: 7,
        }];
        crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(917),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: Some(crate::feature::definitions::FeatureSegmentTable {
                declared_count: u32::try_from(opaque_rows.len() + point_rows.len())
                    .expect("segment count"),
                entity_ref: None,
                rows: (point_rows)
                    .into_iter()
                    .map(crate::feature::segment_rows::SegmentRow::Point)
                    .chain(
                        (opaque_rows)
                            .into_iter()
                            .map(crate::feature::segment_rows::SegmentRow::Opaque),
                    )
                    .collect(),
                offset: 0,
            }),
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                skamps: Some(crate::feature::definitions::SolverSubtable::Declared {
                    rows_end: None,
                    header: crate::feature::definitions::FeatureSolverTableHeader {
                        declared_count: 1,
                        entity_ref: 0,
                        offset: 0,
                    },
                    rows: vec![midpoint(target, 7)],
                }),
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        }
    }

    #[test]
    fn type35_point_locus_establishes_unique_native_line_or_arc_family() {
        let opaque_target = definition(101, true);
        assert_eq!(
            unique_section_incidence_curve_family(&opaque_target, 101),
            Some(SectionEntityIncidenceFamily::LineOrArc)
        );

        let solver_only_target = definition(201, false);
        assert_eq!(
            unique_section_incidence_curve_family(&solver_only_target, 201),
            Some(SectionEntityIncidenceFamily::LineOrArc)
        );
        assert_eq!(
            solver_only_section_entity_family(&solver_only_target, 201),
            Some(SectionEntityIncidenceFamily::LineOrArc)
        );
    }

    fn with_target_role(
        target: u32,
        opaque_target: bool,
        kind: u32,
        sense: u32,
    ) -> crate::feature::definitions::FeatureDefinition {
        let mut definition = definition(target, opaque_target);
        let mut items = vec![crate::feature::definitions::FeatureSkampItem {
            entity_id: target,
            sense,
        }];
        if kind == 0 {
            items.push(crate::feature::definitions::FeatureSkampItem {
                entity_id: 7,
                sense: 0,
            });
        }
        let relations = definition.relations.as_mut().expect("relations");
        crate::decode::tests::declared_solver_rows(&mut relations.skamps).push(
            crate::feature::definitions::FeatureSkamp {
                id: target + 1,
                kind,
                flags: 0,
                status: 0,
                items,
                offset: usize::try_from(target).expect("fixture index fits usize") + 1,
            },
        );
        crate::decode::tests::synchronize_skamp_count(&mut definition);
        definition
    }

    fn target_families(kind: u32, sense: u32) -> [Option<SectionEntityIncidenceFamily>; 3] {
        let opaque_target = with_target_role(101, true, kind, sense);
        let solver_only_target = with_target_role(201, false, kind, sense);
        [
            unique_section_incidence_curve_family(&opaque_target, 101),
            unique_section_incidence_curve_family(&solver_only_target, 201),
            solver_only_section_entity_family(&solver_only_target, 201),
        ]
    }

    #[test]
    fn an_endpoint_role_keeps_the_type35_line_or_arc_family() {
        assert_eq!(
            target_families(0, 2),
            [Some(SectionEntityIncidenceFamily::LineOrArc); 3]
        );
    }

    #[test]
    fn a_unary_line_role_narrows_the_type35_family_to_line() {
        assert_eq!(
            target_families(1, 0),
            [Some(SectionEntityIncidenceFamily::Line); 3]
        );
    }

    #[test]
    fn a_center_role_narrows_the_type35_family_to_arc() {
        assert_eq!(
            target_families(0, 4),
            [Some(SectionEntityIncidenceFamily::Arc); 3]
        );
    }

    #[test]
    fn type35_line_family_requires_unique_native_target() {
        let mut definition = definition(101, true);
        let segments = definition.segments.as_mut().expect("segments");
        segments
            .rows
            .insert(crate::feature::segment_rows::SegmentRow::Opaque(opaque(
                101,
            )));
        segments.declared_count = 2;
        assert_eq!(
            unique_section_incidence_curve_family(&definition, 101),
            None
        );
    }

    #[test]
    fn type_zero_point_locus_establishes_unique_native_point_family() {
        let mut opaque_target = definition(101, true);
        opaque_target
            .relations
            .as_mut()
            .expect("relations")
            .skamps
            .as_mut()
            .expect("skamp table")
            .rows_mut()[0]
            .kind = 0;
        assert_eq!(
            unique_section_incidence_curve_family(&opaque_target, 101),
            Some(SectionEntityIncidenceFamily::Point)
        );

        let mut solver_only_target = definition(201, false);
        solver_only_target
            .relations
            .as_mut()
            .expect("relations")
            .skamps
            .as_mut()
            .expect("skamp table")
            .rows_mut()[0]
            .kind = 0;
        assert_eq!(
            unique_section_incidence_curve_family(&solver_only_target, 201),
            Some(SectionEntityIncidenceFamily::Point)
        );
        assert_eq!(
            solver_only_section_entity_family(&solver_only_target, 201),
            Some(SectionEntityIncidenceFamily::Point)
        );
    }

    #[test]
    fn center_role_normalizes_bounded_curve_solver_family_to_arc() {
        let mut definition = definition(201, false);
        definition.segments.as_mut().expect("segments").rows.insert(
            crate::feature::segment_rows::SegmentRow::Circle(
                crate::feature::definitions::FeatureCircleSegment {
                    construction: false,
                    center_id: 0,
                    radius_ref: 1,
                    external_id: 22,
                    offset: 22,
                },
            ),
        );
        definition
            .segments
            .as_mut()
            .expect("segments")
            .declared_count += 1;
        let relations = definition.relations.as_mut().expect("relations");
        crate::decode::tests::declared_solver_rows(&mut relations.skamps).extend([
            crate::feature::definitions::FeatureSkamp {
                id: 0,
                kind: 0,
                flags: 0,
                status: 35,
                items: vec![
                    crate::feature::definitions::FeatureSkampItem {
                        entity_id: 21,
                        sense: 4,
                    },
                    crate::feature::definitions::FeatureSkampItem {
                        entity_id: 22,
                        sense: 4,
                    },
                ],
                offset: 23,
            },
            crate::feature::definitions::FeatureSkamp {
                id: 1,
                kind: 3,
                flags: 0,
                status: 34,
                items: vec![
                    crate::feature::definitions::FeatureSkampItem {
                        entity_id: 22,
                        sense: 0,
                    },
                    crate::feature::definitions::FeatureSkampItem {
                        entity_id: 21,
                        sense: 2,
                    },
                ],
                offset: 24,
            },
        ]);
        crate::decode::tests::synchronize_skamp_count(&mut definition);

        assert_eq!(
            solver_only_section_entity_family(&definition, 21),
            Some(SectionEntityIncidenceFamily::Arc)
        );
    }
    #[test]
    fn conic_owner_prevents_sense_based_circular_narrowing() {
        for selector in [0, 2, 3, 4] {
            let mut conic = with_target_role(101, true, 0, 4);
            conic
                .segments
                .as_mut()
                .expect("segments")
                .rows
                .edit_opaque(|rows| {
                    rows[0].kind = 58;
                    rows[0].vertical_horizontal = Some(selector);
                });
            assert!(super::DefinitionIncidence::new(&conic).has_conic_owner(101));
            assert_eq!(unique_section_incidence_curve_family(&conic, 101), None);
            conic.segments.as_mut().expect("segments").declared_count += 1;
            assert_eq!(unique_section_incidence_curve_family(&conic, 101), None);
        }
        let unknown = with_target_role(101, true, 0, 4);
        assert!(!super::DefinitionIncidence::new(&unknown).has_conic_owner(101));
        assert_eq!(
            unique_section_incidence_curve_family(&unknown, 101),
            Some(SectionEntityIncidenceFamily::Arc)
        );
    }
}
