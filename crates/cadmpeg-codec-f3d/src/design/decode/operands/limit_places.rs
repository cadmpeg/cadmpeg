// SPDX-License-Identifier: Apache-2.0
//! The components that the termination and profile groups of an Extrude, and
//! the operand groups of the other features that sweep a profile, name
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::construction_groups::take_record_reference;
use crate::container::ContainerScan;
use crate::design::decode::meta::{metadata_for_bulk_stream, unique_typed_frame_where};
use crate::design::decode::scopes::shared_frames::rigid_transform_at;
use crate::design::decode::text::{fixed_relaxed_guid_text, occurrence_key_text};
use crate::ids::native_stream;
use crate::layout::{
    assembly_operand_path_locator as locator, assembly_operand_path_wrapper as path_wrapper,
    assembly_root_operand_path as root_path,
    assembly_typed_rigid_group_identity_locator as typed_locator,
    assembly_wide_operand_path_locator as wide_locator, recipe_selection_v2_prefix as selection_v2,
    recipe_selection_v3_prefix as selection_v3,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::feature::extrude::limit_face::DesignOccurrencePlace;
use crate::records::feature::extrude::profile_places::DesignProfilePlaces;
use crate::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use crate::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::{DesignExtrudeFaceRole, DesignOperandRole};

/// Type of the record between a locator and its occurrence path.
const PATH_WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
/// Bytes of one row-major 4 x 4 f64 matrix.
const MATRIX_LEN: usize = 16 * size_of::<f64>();
/// Most occurrence keys of one path.
const OCCURRENCE_KEY_LIMIT: u32 = 64;

/// The component that one locator of a group names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LimitPlace {
    /// The body context of the component.
    pub(crate) context: DesignRelaxedGuidText,
    pub(crate) place: DesignOccurrencePlace,
}

/// The two places of a termination group that selects a face in another
/// occurrence than the one that the Extrude works in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LimitPlaces {
    pub(crate) own: LimitPlace,
    pub(crate) target: LimitPlace,
}

impl LimitPlaces {
    /// Whether both places are occurrences of one component.
    pub(crate) fn same_component(&self) -> bool {
        same(&self.own.context, &self.target.context)
    }

    /// Whether the places are two occurrences, of two components or of one. Two
    /// equal occurrence paths name one place.
    fn apart(&self) -> bool {
        !self.own.place.is_same_occurrence(&self.target.place)
    }
}

/// The groups that select in another occurrence than the one that their feature
/// works in.
#[derive(Debug, Default)]
pub(crate) struct GroupPlaces {
    /// The places of each termination group, by group.
    pub(crate) limits: HashMap<String, LimitPlaces>,
    /// The components of each profile group and of each operand group of a
    /// scope that [`places_operands`], with the id of the group.
    pub(crate) profiles: Vec<(String, DesignProfilePlaces)>,
}

/// The places of each termination group with one member whose two locators name
/// different occurrences and whose member names the component of the second one,
/// and the components of each profile group and of each operand group of a scope
/// that [`places_operands`], whose two locators name different components.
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
        }
    }
    Ok(places)
}

/// State `profiles` on the scopes that hold their groups, where these are
/// Extrudes or scopes that [`places_operands`].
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

/// Whether `scope` states the components of all its operand groups except the
/// ones that select bodies: a Revolve, a Sweep, a Loft, or a sheet-metal feature
/// that takes a profile.
pub(crate) fn places_operands(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.payload(),
        DesignScopePayload::Revolve(_)
            | DesignScopePayload::Sweep(_)
            | DesignScopePayload::Loft(_)
            | DesignScopePayload::BaseFlange(_)
            | DesignScopePayload::ContourFlange(_)
    )
}

pub(crate) fn selects_operand(group: &DesignConstructionOperandGroup) -> bool {
    !matches!(
        group.role(),
        DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
    ) && !group.members().is_empty()
}

fn selects_limit(group: &DesignConstructionOperandGroup) -> bool {
    group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
        && group.members().len() == 1
}

pub(crate) fn selects_profile(group: &DesignConstructionOperandGroup) -> bool {
    group.role() == DesignOperandRole::PROFILE && !group.members().is_empty()
}

fn same(left: &DesignRelaxedGuidText, right: &DesignRelaxedGuidText) -> bool {
    left.as_str().eq_ignore_ascii_case(right.as_str())
}

/// The records of one Design stream.
struct Reader<'a> {
    bytes: &'a [u8],
    offsets: IndexedRecordOffsets,
    /// The type and the type version of each record class.
    types: Vec<(String, u32)>,
}

impl<'a> Reader<'a> {
    fn open(scan: &'a ContainerScan<'_>, stream: &str) -> Result<Option<Self>, CodecError> {
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            return Ok(None);
        };
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            return Ok(None);
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        Ok(Some(Self {
            bytes,
            offsets: IndexedRecordOffsets::build(bytes),
            types: meta
                .types
                .iter()
                .map(|data| (data.type_guid.as_str().to_owned(), data.version))
                .collect(),
        }))
    }

    /// Add the places of `group` to `places`, where its two locators name
    /// different ones: two occurrences for a termination group, two components
    /// for the other groups. `operand` is whether a scope that
    /// [`places_operands`] holds the group.
    fn group(
        &self,
        group: &DesignConstructionOperandGroup,
        operand: bool,
        places: &mut GroupPlaces,
    ) {
        let [own, target] = group.frame.auxiliary_records.as_slice() else {
            return;
        };
        let scope = group.scope_record_index;
        let named = self
            .place(scope, own.value)
            .zip(self.place(scope, target.value))
            .map(|(own, target)| LimitPlaces { own, target })
            .filter(LimitPlaces::apart);
        let Some(found) = named else {
            return;
        };
        if operand || selects_profile(group) {
            if found.same_component() {
                return;
            }
            let LimitPlaces { own, target } = found;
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
        let [member] = group.members() else {
            return;
        };
        if self
            .member_context(member.value)
            .is_some_and(|context| same(&context, &found.target.context))
        {
            places.limits.insert(group.id.clone(), found);
        }
    }

    /// The offset, the end and the type version of the one record `index` of
    /// the type `guid`.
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

    /// The component that the locator `index` of the scope names.
    fn place(&self, scope: u32, index: u32) -> Option<LimitPlace> {
        let (start, end, version) =
            self.frame(index, LOCATOR_TYPE, |version| matches!(version, 2 | 3 | 5))?;
        let mut at = start
            + match version {
                2 => typed_locator::CONSTRUCTION_REFERENCE,
                3 => locator::NONZERO_RECORD_REFERENCE,
                _ => wide_locator::NONZERO_RECORD_REFERENCE,
            };
        take_record_reference(self.bytes, &mut at)?;
        let identity = *self.bytes.get(at)?;
        at += 1;
        let placement = match identity {
            1 => SketchPlacementMatrix::IDENTITY,
            0 => {
                let matrix = rigid_transform_at(self.bytes, at)?;
                at += MATRIX_LEN;
                matrix
            }
            _ => return None,
        };
        if version != 2 {
            if self.bytes.get(at) != Some(&0) {
                return None;
            }
            at += 1;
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

    /// The one path record that the wrapper `index` names.
    fn wrapped_path(&self, index: u32) -> Option<u32> {
        let (start, end, _) = self.frame(index, PATH_WRAPPER_TYPE_GUID, |version| version == 1)?;
        let mut at = start + path_wrapper::PATH_REFERENCE;
        let (path, _) = take_record_reference(self.bytes, &mut at)?;
        let one = View::u32_le_at(self.bytes, start + path_wrapper::CONSTANT_ONE_WORD);
        (one == Some(1) && at == end).then_some(path)
    }

    /// The body context of the component at the end of the path `index`, and
    /// the occurrence keys of the path.
    fn path(&self, index: u32) -> Option<(DesignRelaxedGuidText, Vec<DesignOccurrenceKey>)> {
        let (start, end, _) = self.frame(index, TYPED_OCCURRENCE_PATH_TYPE_GUID, |version| {
            version == 4
        })?;
        let bytes = self.bytes.get(..end)?;
        let count = View::u32_le_at(bytes, start + root_path::COUNT)?;
        if count == 0 {
            if end.checked_sub(start) != Some(root_path::LEN) {
                return None;
            }
            let (context, _) = guid(bytes, start + root_path::SECOND_IDENTITY)?;
            return Some((context, Vec::new()));
        }
        if count > OCCURRENCE_KEY_LIMIT {
            return None;
        }
        let mut at = start + root_path::ROOT_KEY;
        let mut keys = Vec::new();
        for _ in 0..count {
            let (key, next) = occurrence_key_text(bytes, at).ok()??;
            keys.push(key);
            at = next;
        }
        let (_, context_at) = guid(bytes, at)?;
        let (context, _) = guid(bytes, context_at)?;
        Some((context, keys))
    }

    /// The context GUID that the recipe selection `index` stores.
    fn member_context(&self, index: u32) -> Option<DesignRelaxedGuidText> {
        let (start, end, version) =
            self.frame(index, SELECTION_TYPE, |version| matches!(version, 2 | 3))?;
        let bytes = self.bytes.get(..end)?;
        let mut at = start
            + if version == 2 {
                selection_v2::NESTED_REFERENCE
            } else {
                selection_v3::NESTED_REFERENCE
            };
        take_record_reference(bytes, &mut at)?;
        if View::u32_le_at(bytes, at)? != 1 {
            return None;
        }
        let (_, context_at) = guid(bytes, at + 4)?;
        Some(guid(bytes, context_at)?.0)
    }
}

/// The LP-UTF16 GUID at `at`, and the offset after it.
fn guid(bytes: &[u8], at: usize) -> Option<(DesignRelaxedGuidText, usize)> {
    fixed_relaxed_guid_text(bytes, at).ok()?
}

#[cfg(test)]
mod tests;
