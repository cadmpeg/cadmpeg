// SPDX-License-Identifier: Apache-2.0
//! The components that the start, termination and profile groups of an Extrude,
//! and the operand groups of the other features that sweep a profile and of a
//! `Split`, name
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::F3dLossCode;
use cadmpeg_ir::report::loss::LossNote;
use std::cell::Cell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::construction_groups::take_record_reference;
use crate::container::ContainerScan;
use crate::design::decode::body_reference_tails::TYPE_GUID as BODY_SELECTION_TYPE;
use crate::design::decode::meta::{metadata_for_bulk_stream, unique_typed_frame_where};
use crate::design::decode::scopes::shared_frames::rigid_transform_at;
use crate::design::decode::text::{fixed_relaxed_guid_text, unbraced_guid};
use crate::design::extrusions::Extrusion;
use crate::design::scope_members::ScopeGroups;
use crate::layout::{
    assembly_operand_path_locator as locator, assembly_root_operand_path as root_path,
    assembly_typed_rigid_group_identity_locator as typed_locator,
    assembly_wide_operand_path_locator as wide_locator,
    body_reference_persistent_pair as persistent_pair,
    body_reference_tail_prefix as body_selection, recipe_selection_v2_prefix as selection_v2,
    recipe_selection_v3_prefix as selection_v3,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

pub(crate) mod combine_tools;

use crate::design::decode::occurrence_path::PATH_WRAPPER_TYPE_GUID;
/// Bytes of one row-major 4 x 4 f64 matrix.
const MATRIX_LEN: usize = 16 * size_of::<f64>();

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LimitPlace {
    pub(crate) context: DesignRelaxedGuidText,
    pub(crate) place: DesignOccurrencePlace,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfirmedEnd {
    /// The face of the history of the Extrude with the names of the target,
    /// where an end cap agrees with it too.
    pub(crate) own_copy: Option<i64>,
}

/// The two places of a start or termination group that selects a face in another
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LimitPlaces {
    pub(crate) own: LimitPlace,
    pub(crate) target: LimitPlace,
    /// Set where the end is in the other component although the member also
    /// names a face in the history of the Extrude.
    pub(crate) confirmed: Option<ConfirmedEnd>,
}

impl LimitPlaces {
    /// Whether no face that a rule selects in the history of the Extrude, at
    /// its place in the component of the Extrude, is the selected one.
    pub(crate) fn elsewhere(&self) -> bool {
        self.confirmed.is_some() || self.same_component()
    }

    pub(crate) fn same_component(&self) -> bool {
        same(&self.own.context, &self.target.context)
    }

    fn apart(&self) -> bool {
        !self.own.place.is_same_occurrence(&self.target.place)
    }
}

#[derive(Debug, Default)]
pub(crate) struct GroupPlaces {
    /// The places of each start or termination group, by group.
    pub(crate) limits: HashMap<String, LimitPlaces>,
    pub(crate) profiles: Vec<(String, DesignProfilePlaces)>,
    /// The places of each profile group of an Extrude whose members all select
    /// in the component that its second locator names.
    pub(crate) recipe_profiles: HashMap<String, LimitPlaces>,
    /// The path records that are not read.
    pub(crate) losses: Vec<LossNote>,
}

/// The places of each start or termination group with one member whose two locators name
pub(crate) fn read(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
) -> Result<GroupPlaces, CodecError> {
    let swept = scopes
        .iter()
        .filter(|scope| places_operands(scope))
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
        .collect::<HashSet<_>>();
    let mut readers = HashMap::new();
    let mut places = GroupPlaces::default();
    for group in groups {
        if group.frame.auxiliary_records.len() != 2 {
            continue;
        }
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let operand = selects_operand(group) && swept.contains(&(stream, group.scope_record_index));
        if !(operand || selects_limit(group) || selects_profile(group)) {
            continue;
        }
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => slot.insert(Reader::open(scan, stream)?),
        };
        if let Some(reader) = reader {
            reader.group(group, operand, &mut places);
            if let Some(path) = reader.refused.take() {
                places.losses.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
                    "Operand group {}: path record {path} is not read; the component that the group selects in is not stated",
                    group.id
                )));
            }
        }
    }
    Ok(places)
}

/// Give each Extrude the places that its sole profile group stores.
pub(crate) fn bind_extrude_profiles(
    extrusions: &mut [Extrusion<'_>],
    groups: &[DesignConstructionOperandGroup],
    profiles: &[(String, DesignProfilePlaces)],
) {
    if profiles.is_empty() {
        return;
    }
    let groups = ScopeGroups::of(groups);
    for extrusion in extrusions {
        let own = groups.of_scope(extrusion.scope).iter();
        let Some(group) = sole(own.filter(|group| selects_profile(group))) else {
            continue;
        };
        extrusion.profile_places = profiles
            .iter()
            .find(|(id, _)| *id == group.id)
            .map(|(_, places)| places.clone());
    }
}

pub(crate) fn state_profiles(
    scopes: &mut [DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    profiles: Vec<(String, DesignProfilePlaces)>,
) {
    for (id, places) in profiles {
        let Some(group) = groups.iter().find(|group| group.id == id) else {
            continue;
        };
        let holder = scopes.iter_mut().find(|scope| {
            scope.record_index == group.scope_record_index
                && native_stream(&scope.id) == native_stream(&id)
        });
        let Some(holder) = holder else {
            continue;
        };
        if places_operands(holder) {
            holder.operand_places.push(places);
        } else if let DesignScopePayloadMut::Extrude(Some(extrude)) = holder.payload_mut() {
            extrude.extrude_profile_places.push(places);
        }
    }
}

pub(crate) fn places_operands(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.payload(),
        DesignScopePayload::Revolve(_)
            | DesignScopePayload::Sweep(_)
            | DesignScopePayload::Loft(_)
            | DesignScopePayload::BaseFlange(_)
            | DesignScopePayload::ContourFlange(_)
            | DesignScopePayload::Split(_)
    )
}

pub(crate) fn selects_operand(group: &DesignConstructionOperandGroup) -> bool {
    !matches!(
        group.role(),
        DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
    ) && !group.members().is_empty()
}

fn selects_limit(group: &DesignConstructionOperandGroup) -> bool {
    group.extrude_face_role().is_some() && group.members().len() == 1
}

pub(crate) fn selects_profile(group: &DesignConstructionOperandGroup) -> bool {
    group.role() == DesignOperandRole::PROFILE && !group.members().is_empty()
}

fn same(left: &DesignRelaxedGuidText, right: &DesignRelaxedGuidText) -> bool {
    left.as_str().eq_ignore_ascii_case(right.as_str())
}

/// The components that the locator pairs of one Design stream name.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    offsets: IndexedRecordOffsets,
    types: Vec<(String, u32)>,
    /// The path record that a locator names and that is not read.
    refused: Cell<Option<u32>>,
}

impl<'a> Reader<'a> {
    pub(crate) fn open(
        scan: &'a ContainerScan<'_>,
        stream: &str,
    ) -> Result<Option<Self>, CodecError> {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            return Ok(None);
        };
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            return Ok(None);
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        Ok(Some(Self {
            refused: Cell::new(None),
            bytes,
            offsets: IndexedRecordOffsets::build(bytes),
            types: meta
                .types
                .iter()
                .map(|data| (data.type_guid.as_str().to_owned(), data.version))
                .collect(),
        }))
    }

    /// different ones: two occurrences for a start or termination group, two
    /// components for the other groups. `operand` is whether a scope that
    fn group(
        &self,
        group: &DesignConstructionOperandGroup,
        operand: bool,
        places: &mut GroupPlaces,
    ) {
        let Some(found) = self.places(group).filter(LimitPlaces::apart) else {
            return;
        };
        if operand || selects_profile(group) {
            if found.same_component() {
                return;
            }
            if !operand && self.selects_in(group, &found.target) {
                places
                    .recipe_profiles
                    .insert(group.id.clone(), found.clone());
            }
            let LimitPlaces { own, target, .. } = found;
            places.profiles.push((
                group.id.clone(),
                DesignProfilePlaces {
                    group_record_index: group.record_index,
                    own: own.place,
                    source: target.place,
                },
            ));
            return;
        }
        if matches!(group.members(), [_]) && self.selects_in(group, &found.target) {
            places.limits.insert(group.id.clone(), found);
        }
    }

    /// The two components that the locators of `group` name.
    pub(crate) fn places(&self, group: &DesignConstructionOperandGroup) -> Option<LimitPlaces> {
        let [own, target] = group.frame.auxiliary_records.as_slice() else {
            return None;
        };
        let scope = group.scope_record_index;
        Some(LimitPlaces {
            own: self.place(scope, own.value)?,
            target: self.place(scope, target.value)?,
            confirmed: None,
        })
    }

    /// Whether each member of `group` is a recipe selection in the component of
    /// `place`.
    fn selects_in(&self, group: &DesignConstructionOperandGroup, place: &LimitPlace) -> bool {
        group.members().iter().all(|member| {
            self.recipe_context(member.value)
                .is_some_and(|context| same(&context, &place.context))
        })
    }

    /// Whether the context of each member of `group` names the component of
    /// `place`. `None` where the context of a member is not read.
    pub(crate) fn names(
        &self,
        group: &DesignConstructionOperandGroup,
        place: &LimitPlace,
    ) -> Option<bool> {
        let contexts = group
            .members()
            .iter()
            .map(|member| {
                self.recipe_context(member.value)
                    .or_else(|| self.body_context(member.value))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(contexts.iter().all(|context| same(context, &place.context)))
    }

    fn frame(
        &self,
        index: u32,
        guid: &str,
        accepts: impl Fn(u32) -> bool,
    ) -> Option<(usize, usize, u32)> {
        unique_typed_frame_where(
            &self.offsets,
            &self.types,
            self.bytes.len(),
            index,
            guid,
            accepts,
        )
    }

    fn place(&self, scope: u32, index: u32) -> Option<LimitPlace> {
        let (start, end, version) =
            self.frame(index, LOCATOR_TYPE, |version| matches!(version, 2 | 3 | 5))?;
        let mut at = start.checked_add(match version {
            2 => typed_locator::CONSTRUCTION_REFERENCE,
            3 => locator::NONZERO_RECORD_REFERENCE,
            _ => wide_locator::NONZERO_RECORD_REFERENCE,
        })?;
        take_record_reference(self.bytes, &mut at)?;
        let identity = *self.bytes.get(at)?;
        at = at.checked_add(1_usize)?;
        let placement = match identity {
            1 => SketchPlacementMatrix::IDENTITY,
            0 => {
                let matrix = rigid_transform_at(self.bytes, at)?;
                at = at.checked_add(MATRIX_LEN)?;
                matrix
            }
            _ => return None,
        };
        if version != 2 {
            if self.bytes.get(at) != Some(&0) {
                return None;
            }
            at = at.checked_add(1_usize)?;
        }
        let (backlink, _) = take_record_reference(self.bytes, &mut at)?;
        let (wrapper, _) = take_record_reference(self.bytes, &mut at)?;
        if backlink != scope || end.checked_sub(at) != Some(6) {
            return None;
        }
        let (context, keys) = self.path(self.wrapped_path(wrapper)?)?;
        Some(LimitPlace {
            context,
            place: DesignOccurrencePlace { keys, placement },
        })
    }

    fn wrapped_path(&self, index: u32) -> Option<u32> {
        let (start, end, _) = self.frame(index, PATH_WRAPPER_TYPE_GUID, |version| {
            version == crate::design::decode::occurrence_path::PATH_WRAPPER_VERSION
        })?;
        crate::design::decode::occurrence_path::parse_wrapper_path(self.bytes.get(start..end)?)
    }

    fn path(&self, index: u32) -> Option<(DesignRelaxedGuidText, Vec<DesignOccurrenceKey>)> {
        let (start, end, _) = self.frame(index, TYPED_OCCURRENCE_PATH_TYPE_GUID, |version| {
            version == crate::design::decode::occurrence_path::TYPED_OCCURRENCE_PATH_VERSION
        })?;
        let frame = self.bytes.get(start..end)?;
        let path = if View::u32_le_at(frame, root_path::COUNT) == Some(0) {
            crate::design::decode::occurrence_path::parse_root_path(frame)
                .map(|(_, _, context)| (context, Vec::new()))
        } else {
            crate::design::decode::occurrence_path::parse_path_keys(frame)
                .and_then(|(keys, context)| Some((context?, keys)))
        };
        if path.is_none() {
            self.refused.set(Some(index));
        }
        path
    }

    /// The context of the whole-body selection at `index`, without its braces.
    fn body_context(&self, index: u32) -> Option<DesignRelaxedGuidText> {
        let (start, end, _) = self.frame(index, BODY_SELECTION_TYPE, |version| version == 1)?;
        let bytes = self.bytes.get(..end)?;
        let count_at = start.checked_add(body_selection::REFERENCE_COUNT)?;
        let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
        let pairs = count.checked_mul(persistent_pair::LEN)?;
        let context_at = context_at(
            bytes,
            count_at.checked_add(size_of::<u32>())?.checked_add(pairs)?,
        )?;
        let (text, _) = lp_utf16_bounded(bytes, context_at, 36..=38)?;
        let (text, _) = unbraced_guid(text, context_at)?;
        (text.len() == 36).then_some(text)?.try_into().ok()
    }

    /// The context of the recipe selection at `index`.
    fn recipe_context(&self, index: u32) -> Option<DesignRelaxedGuidText> {
        let (start, end, version) =
            self.frame(index, SELECTION_TYPE, |version| matches!(version, 2 | 3))?;
        let bytes = self.bytes.get(..end)?;
        let nested = if version == 2 {
            selection_v2::NESTED_REFERENCE
        } else {
            selection_v3::NESTED_REFERENCE
        };
        Some(guid(bytes, context_at(bytes, start.checked_add(nested)?)?)?.0)
    }
}

/// The offset of the context of a selection with one context, whose nested
/// reference is at `at`.
fn context_at(bytes: &[u8], mut at: usize) -> Option<usize> {
    take_record_reference(bytes, &mut at)?;
    if View::u32_le_at(bytes, at)? != 1 {
        return None;
    }
    Some(guid(bytes, at.checked_add(4_usize)?)?.1)
}

fn guid(bytes: &[u8], at: usize) -> Option<(DesignRelaxedGuidText, usize)> {
    fixed_relaxed_guid_text(bytes, at)
}

#[cfg(test)]
mod tests;
