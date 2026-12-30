// SPDX-License-Identifier: Apache-2.0
//! Hole-local dimensional sections and qualified length inference.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::NonZeroLength;

use crate::container::{section_region, ContainerScan};
use crate::feature::definitions::FeatureDefinition;
use crate::feature::dimensions::ModelDimension;
use crate::psb;

use super::super::super::feature_history::dimensions::{
    feature_dimension_table_complete, feature_relation_table_complete,
};
use crate::uniqueness::exactly_one;

const EPS_DIMENSION_JOIN: f64 = 1.0e-9;
const EPS_LENGTH_SPAN: f64 = 1.0e-9;

fn dimension_ids(section: &FeatureDefinition) -> Option<Vec<u32>> {
    if let Some(placement) = &section.section_3d {
        if !placement.dimension_ids.is_empty() {
            return Some(placement.dimension_ids.clone());
        }
    }
    let table = section.order_table.as_ref()?;
    (table.has_prototype && table.is_complete()).then_some(())?;
    let last = table.rows.last()?;
    let mut view = View::over_retained(&section.body);
    view.seek(last.offset.checked_sub(section.offset)?)?;
    for expected in [last.external_id, last.internal_id, last.bitmask] {
        (psb::complete_compact(&mut view)? == expected).then_some(())?;
    }
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
    }
    matches!(view.u8()?, 0xf2 | 0xf3).then_some(())?;
    (view.u8()? == 0xf7).then_some(())?;
    psb::complete_compact(&mut view)?;
    if view.unread().first() == Some(&0) {
        view.skip(1)?;
    }
    (view.u8()? == 0xf8).then_some(())?;
    let declared = psb::complete_compact(&mut view)?;
    let count = view.counted(u64::from(declared), 1)?.get();
    let mut ids = Vec::new();
    for _ in 0..count {
        ids.push(psb::complete_compact(&mut view)?);
    }
    (view.unread().first() == Some(&0xeb)).then_some(ids)
}

fn model_slots(scan: &ContainerScan<'_>) -> Option<Vec<(u32, ModelDimension)>> {
    let mut slots = Vec::new();
    for section in scan
        .framing
        .sections
        .iter()
        .filter(|section| matches!(section.name(), "FullMData" | "BasFullData"))
    {
        let data = section_region(scan.framing.data.as_ref(), section)?;
        let Some(elements) = crate::feature::dimensions::array_elements(data) else {
            continue;
        };
        for (span, dimension) in elements {
            if let Some(dimension) = dimension {
                slots.push((u32::try_from(span.slot).ok()?, dimension));
            }
        }
    }
    Some(slots)
}

fn listed_owner(section: &FeatureDefinition, slots: &[(u32, ModelDimension)]) -> Option<u32> {
    let ids = dimension_ids(section)?;
    let table = section.dimensions.as_ref()?;
    (feature_dimension_table_complete(table) && ids.len() == table.rows.len() && !ids.is_empty())
        .then_some(())?;
    let mut owner = None;
    for (ordinal, (id, row)) in ids.iter().zip(&table.rows).enumerate() {
        matches!(row.dimension_type, 1 | 2 | 10).then_some(())?;
        if table
            .rows
            .iter()
            .take(ordinal)
            .any(|previous| previous.external_id >= row.external_id)
        {
            return None;
        }
        if ids.iter().take(ordinal).any(|previous| previous == id) {
            return None;
        }
        let (_, element) = exactly_one(slots.iter().filter(|(slot, _)| slot == id))?;
        let angular = element.dim_type == crate::feature::dimensions::ANGULAR_DIMENSION_TYPE;
        (angular == (row.dimension_type == 10)).then_some(())?;
        let value = row.value.resolved()?;
        let stored = element.value?;
        let agrees = |expected: f64| {
            expected.is_finite()
                && stored.is_finite()
                && (expected.abs() - stored.abs()).abs()
                    <= EPS_DIMENSION_JOIN * expected.abs().max(stored.abs()).max(1.0)
        };
        let matches = if angular {
            agrees(value.to_degrees())
        } else {
            agrees(value) || (row.dimension_type == 2 && agrees(2.0 * value))
        };
        matches.then_some(())?;
        let feature = element.feature_id?;
        (*owner.get_or_insert(feature) == feature).then_some(())?;
    }
    owner
}

fn is_hole(section: &FeatureDefinition) -> bool {
    section.identity.schema_id().map(std::num::NonZeroU32::get) == Some(911)
}

pub(super) fn owned_section<'a>(
    scan: &'a ContainerScan<'_>,
    feature: u32,
) -> Option<&'a FeatureDefinition> {
    let mut owned = scan
        .features
        .definitions
        .iter()
        .filter(|section| is_hole(section) && section.identity.owner_feature_id() == Some(feature))
        .peekable();
    if owned.peek().is_some() {
        return exactly_one(owned);
    }
    let slots = model_slots(scan)?;
    exactly_one(scan.features.definitions.iter().filter(|section| {
        is_hole(section)
            && section.identity.owner_feature_id().is_none()
            && listed_owner(section, &slots) == Some(feature)
    }))
}

/// The class-911 sections that can state the counterbore sizes of one hole.
#[derive(Debug, Default)]
pub(super) struct DimensionSections<'a> {
    /// The sections of the hole itself.
    pub(super) own: Vec<&'a FeatureDefinition>,
    /// The sections that a proof from the generated geometry can use.
    pub(super) proving: Vec<&'a FeatureDefinition>,
}

impl<'a> DimensionSections<'a> {
    fn of_the_hole(own: Vec<&'a FeatureDefinition>) -> Self {
        Self {
            proving: own.clone(),
            own,
        }
    }
}

pub(super) fn dimension_sections<'a>(
    scan: &'a ContainerScan<'_>,
    feature: u32,
) -> DimensionSections<'a> {
    let holes = || {
        scan.features
            .definitions
            .iter()
            .filter(|section| is_hole(section))
    };
    let unique = |owned: Vec<&'a FeatureDefinition>| {
        if owned.len() == 1 {
            DimensionSections::of_the_hole(owned)
        } else {
            DimensionSections::default()
        }
    };
    let owned = holes()
        .filter(|section| section.identity.owner_feature_id() == Some(feature))
        .collect::<Vec<_>>();
    if !owned.is_empty() {
        return unique(owned);
    }
    let slots = model_slots(scan).unwrap_or_default();
    let candidates = holes()
        .filter(|section| section.identity.owner_feature_id().is_none())
        .map(|section| (section, listed_owner(section, &slots)))
        .collect::<Vec<_>>();
    let owned = candidates
        .iter()
        .filter_map(|(section, owner)| (*owner == Some(feature)).then_some(*section))
        .collect::<Vec<_>>();
    if !owned.is_empty() {
        return unique(owned);
    }
    let unbound = candidates
        .into_iter()
        .filter_map(|(section, owner)| {
            (owner.is_none() && dimension_ids(section).is_none()).then_some(section)
        })
        .collect::<Vec<_>>();
    let entry = super::super::drilled::current_definitions::current_entry_range(scan, feature);
    if let Some(entry) = entry {
        if holes().any(|section| section.dimensions.is_some() && entry.contains(&section.offset)) {
            return DimensionSections::of_the_hole(
                unbound
                    .into_iter()
                    .filter(|section| entry.contains(&section.offset))
                    .collect(),
            );
        }
    } else if scan
        .framing
        .sections
        .iter()
        .any(|section| section.name() == "FeatDefs")
    {
        return DimensionSections::default();
    }
    DimensionSections {
        own: Vec::new(),
        proving: unbound,
    }
}

pub(in crate::decode) fn length(
    scan: &ContainerScan<'_>,
    feature: u32,
    measured: NonZeroLength,
) -> Option<NonZeroLength> {
    let section = owned_section(scan, feature)?;
    let table = section.dimensions.as_ref()?;
    (feature_dimension_table_complete(table)
        && table.rows.len() == 4
        && table
            .rows
            .iter()
            .map(|row| row.dimension_type)
            .eq([1, 2, 2, 2])
        && table
            .rows
            .iter()
            .enumerate()
            .all(|(ordinal, row)| usize::try_from(row.external_id).ok() == Some(ordinal)))
    .then_some(())?;
    super::counterbore_unenveloped_dimension_values(std::iter::once(table))?;
    let relations = section.relations.as_ref()?;
    feature_relation_table_complete(relations).then_some(())?;
    let points = |dimension| {
        let relation = exactly_one(
            relations
                .rows
                .iter()
                .filter(|row| row.dimension_id == dimension),
        )?;
        (relation.relation_type == 0 && relation.sign == 1).then_some(())?;
        let [[Some(first), Some(second), ..], ..] = relation.operand_vectors? else {
            return None;
        };
        (first != second).then_some([first, second])
    };
    let depth_points = points(Some(0))?;
    let length_points = points(Some(3))?;
    (length_points
        .iter()
        .filter(|point| depth_points.contains(point))
        .count()
        == 1)
        .then_some(())?;
    let depth = table.rows.first()?.value.resolved()?.abs();
    let length = table.rows.get(3)?.value.resolved()?.abs();
    let span = measured.get().abs();
    (depth.is_finite()
        && depth > 0.0
        && length.is_finite()
        && length > depth
        && length >= span - EPS_LENGTH_SPAN * span.max(1.0))
    .then_some(())?;
    NonZeroLength::new(length)
}

#[cfg(test)]
mod tests;
