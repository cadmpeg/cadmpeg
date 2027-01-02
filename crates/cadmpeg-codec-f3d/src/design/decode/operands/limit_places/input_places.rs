// SPDX-License-Identifier: Apache-2.0
//! The components of a `WorkPlane`, of pasted bodies or of a rectangular pattern,
//! and of the bodies that their inputs select in another component
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::{same, take_record_reference, LimitPlace, Reader};
use crate::container::ContainerScan;
use crate::design::decode::body_consumers::OPERAND_GROUP_TYPE_GUID;
use crate::design::decode::placement_construction::work_planes::unique_placement;
use crate::design::decode::scopes::base_feature::PASTE_BODIES_TYPE_GUID;
use crate::layout::{
    rectangular_pattern_compact_extent_direction_record as compact,
    rectangular_pattern_direction_record as direction_frame,
};
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignRectangularPatternConstruction, DesignRectangularPatternDirection,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;

/// Offset of the presence byte of the property block of a record.
const PROPERTIES: usize = 20;
/// Offset of the selection count of a direction record that stores a flag byte
/// before its three numbers.
const FLAGGED_COUNT: usize = direction_frame::SELECTION_COUNT + 1;

/// Read the components of each `WorkPlane`, of each paste of copies and of each
/// pattern direction that stores two locators behind its inputs.
pub(crate) fn bind(
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> Result<(), CodecError> {
    let mut readers = HashMap::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id).map(str::to_owned) else {
            continue;
        };
        let plane = Inputs::of_plane(scope, placements);
        let paste = Paste::of(scope);
        let directions = scope
            .rectangular_pattern_construction()
            .map_or(&[][..], DesignRectangularPatternConstruction::directions);
        if plane.is_none() && paste.is_none() && directions.is_empty() {
            continue;
        }
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => {
                let reader = Reader::open(scan, slot.key())?;
                slot.insert(reader)
            }
        };
        if let Some(reader) = reader {
            let pasted = paste.and_then(|paste| reader.pasted(&paste));
            let directions = directions
                .iter()
                .filter_map(|direction| reader.direction(scope.record_index, direction));
            let inputs = plane.into_iter().chain(pasted.into_iter().flatten());
            scope.input_places = inputs
                .chain(directions)
                .flat_map(|inputs| reader.input_places(&inputs))
                .collect();
        }
    }
    Ok(())
}

/// The selections of one operand group and its two locators.
#[derive(Debug, PartialEq)]
pub(super) struct Inputs {
    /// The record that both locators name.
    pub(super) holder: u32,
    pub(super) group: u32,
    /// What the picks of the feature state of each selection, and its record.
    pub(super) selections: Vec<(u32, u32)>,
    pub(super) locators: [u32; 2],
}

impl Inputs {
    pub(super) fn of_plane(
        scope: &DesignParameterScope,
        placements: &[DesignPlacementConstruction],
    ) -> Option<Self> {
        let placement = unique_placement(scope, placements)?;
        let (selections, locators) = located_members(placement.base_level.value.as_slice(), 0)?;
        Some(Self {
            holder: scope.record_index,
            group: u32::try_from(placement.record_index).ok()?,
            selections: selections.into_iter().map(|input| (input, input)).collect(),
            locators,
        })
    }
}

/// The source bodies of a paste object that keeps them, in the order of its body
/// groups.
pub(super) struct Paste {
    pub(super) object: u32,
    pub(super) sources: Vec<u32>,
}

impl Paste {
    fn of(scope: &DesignParameterScope) -> Option<Self> {
        let stored = scope.base_feature_construction()?;
        let DesignBaseFeatureConstruction::TimelineOwnedBodies { owner_record, .. } = stored else {
            return None;
        };
        let sources = stored.copy_source_suffixes();
        let sources = sources.map(|suffix| u32::try_from(suffix).ok());
        let sources = sources.collect::<Option<Vec<_>>>()?;
        (!sources.is_empty()).then_some(Self {
            object: *owner_record,
            sources,
        })
    }
}

/// The counted members of an operand group at `at`, and the two locators that
/// follow them. `None` where a locator is null.
pub(super) fn located_members(bytes: &[u8], mut at: usize) -> Option<(Vec<u32>, [u32; 2])> {
    let count = View::u32_le_at(bytes, at)?;
    at = at.checked_add(size_of::<u32>())?;
    let mut next = || Some(take_record_reference(bytes, &mut at)?.0);
    let members = (0..count).map(|_| next()).collect::<Option<Vec<_>>>()?;
    Some((members, [next()?, next()?]))
}

impl Reader<'_> {
    /// The selection of `direction` and the two locators behind it. `holder` is
    /// the scope of the pattern.
    pub(super) fn direction(
        &self,
        holder: u32,
        direction: &DesignRectangularPatternDirection,
    ) -> Option<Inputs> {
        let origin = usize::try_from(direction.origin_offset).ok()?;
        let record = self
            .bytes
            .get(origin.checked_sub(direction_frame::ORIGIN)?..)?;
        let selection = direction.selection_record_index;
        let locators = [compact::SELECTION_COUNT, FLAGGED_COUNT]
            .into_iter()
            .filter_map(|count_at| located_members(record, count_at))
            .find(|(members, _)| *members == [selection])?
            .1;
        Some(Inputs {
            holder,
            group: direction.record_index,
            selections: vec![(selection, selection)],
            locators,
        })
    }

    /// The body groups of `paste` that store two locators, each with its source
    /// body.
    pub(super) fn pasted(&self, paste: &Paste) -> Option<Vec<Inputs>> {
        let (start, end, _) = self.frame(paste.object, PASTE_BODIES_TYPE_GUID, |_| true)?;
        let object = self.bytes.get(start..end)?;
        let mut at = PropertyBlock::read(object, PROPERTIES)?.end();
        let count = usize::try_from(View::u32_le_at(object, at)?).ok()?;
        if count != paste.sources.len() {
            return None;
        }
        at = at.checked_add(size_of::<u32>())?;
        let groups = paste.sources.iter().map(|&source| {
            let (group, _) = take_record_reference(object, &mut at)?;
            Some((source, group))
        });
        let groups = groups.collect::<Option<Vec<_>>>()?;
        let of = |(source, group)| {
            let (start, end, _) =
                self.frame(group, OPERAND_GROUP_TYPE_GUID, |version| version == 1)?;
            let record = self.bytes.get(start..end)?;
            let count_at = PropertyBlock::read(record, PROPERTIES)?.end();
            let (members, locators) = located_members(record, count_at)?;
            let [member] = members.as_slice() else {
                return None;
            };
            Some(Inputs {
                holder: paste.object,
                group,
                selections: vec![(source, *member)],
                locators,
            })
        };
        Some(groups.into_iter().filter_map(of).collect())
    }

    /// The places of each selection of `inputs` that is a recipe selection or a
    /// whole-body selection in another component than that of the first locator.
    pub(super) fn input_places(&self, inputs: &Inputs) -> Vec<DesignInputPlaces> {
        let [own, source] = inputs.locators.map(|at| self.place(inputs.holder, at));
        let Some((own, source)) = own.zip(source) else {
            return Vec::new();
        };
        if same(&own.context, &source.context) || own.place.is_same_occurrence(&source.place) {
            return Vec::new();
        }
        let selected = inputs.selections.iter();
        selected
            .filter_map(|&selected| self.selected_places(selected, inputs.group, [&own, &source]))
            .collect()
    }

    fn selected_places(
        &self,
        (input, selection): (u32, u32),
        group: u32,
        [own, source]: [&LimitPlace; 2],
    ) -> Option<DesignInputPlaces> {
        let context = self
            .recipe_context(selection)
            .or_else(|| self.body_context(selection))?;
        (!same(&context, &own.context)).then(|| DesignInputPlaces {
            input,
            context_id: source.context.clone(),
            selects_elsewhere: !same(&context, &source.context),
            places: DesignProfilePlaces {
                group_record_index: group,
                own: own.place.clone(),
                source: source.place.clone(),
            },
        })
    }
}
