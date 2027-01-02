// SPDX-License-Identifier: Apache-2.0
//! The components of a `WorkPlane` and of the bodies that its inputs select in
//! another component
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::{same, take_record_reference, LimitPlace, Reader};
use crate::container::ContainerScan;
use crate::design::decode::placement_construction::work_planes::unique_placement;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;

/// Read the components of each `WorkPlane` whose placement stores two locators
/// behind its inputs.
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
        let Some(inputs) = Inputs::of_plane(scope, placements) else {
            continue;
        };
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => {
                let reader = Reader::open(scan, slot.key())?;
                slot.insert(reader)
            }
        };
        if let Some(reader) = reader {
            scope.input_places = reader.input_places(&inputs);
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
    pub(super) selections: Vec<u32>,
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
            selections,
            locators,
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
    /// The places of each selection of `inputs` that is a recipe selection in
    /// another component than that of the first locator.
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
            .filter_map(|&input| self.selected_places(input, inputs.group, &own, &source))
            .collect()
    }

    fn selected_places(
        &self,
        input: u32,
        group: u32,
        own: &LimitPlace,
        source: &LimitPlace,
    ) -> Option<DesignInputPlaces> {
        let context = self.recipe_context(input)?;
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
