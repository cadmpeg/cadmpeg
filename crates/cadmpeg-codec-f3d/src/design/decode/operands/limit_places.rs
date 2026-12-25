// SPDX-License-Identifier: Apache-2.0
//! The components that the termination groups of an Extrude name
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::hash_map::Entry;
use std::collections::HashMap;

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
    assembly_root_operand_path as root_path, assembly_wide_operand_path_locator as wide_locator,
    recipe_selection_v2_prefix as selection_v2, recipe_selection_v3_prefix as selection_v3,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::feature::extrude::limit_face::DesignOccurrencePlace;
use crate::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use crate::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;

/// Type of the record between a locator and its occurrence path.
const PATH_WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
/// Bytes of one row-major 4 x 4 f64 matrix.
const MATRIX_LEN: usize = 16 * size_of::<f64>();
/// Most occurrence keys of one path.
const OCCURRENCE_KEY_LIMIT: u32 = 64;

/// The component that one locator of a termination group names.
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

    /// Whether the places are two components, or two occurrences of one.
    fn apart(&self) -> bool {
        !self.same_component() || !self.own.place.is_same_occurrence(&self.target.place)
    }
}

/// The places of each termination group with one member whose two locators name
/// different occurrences and whose member names the component of the second one,
/// by group.
pub(crate) fn read(
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
) -> Result<HashMap<String, LimitPlaces>, CodecError> {
    let mut readers = HashMap::new();
    let mut places = HashMap::new();
    for group in groups {
        let ([member], [own, target], Some(DesignExtrudeFaceRole::Termination)) = (
            group.members(),
            group.frame.auxiliary_records.as_slice(),
            group.extrude_face_role(),
        ) else {
            continue;
        };
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => slot.insert(Reader::open(scan, stream)?),
        };
        let Some(reader) = reader else {
            continue;
        };
        let scope = group.scope_record_index;
        let read = reader
            .place(scope, own.value)
            .zip(reader.place(scope, target.value))
            .zip(reader.member_context(member.value));
        let Some(((own, target), context)) = read else {
            continue;
        };
        let found = LimitPlaces { own, target };
        if same(&context, &found.target.context) && found.apart() {
            places.insert(group.id.clone(), found);
        }
    }
    Ok(places)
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
            self.frame(index, LOCATOR_TYPE, |version| matches!(version, 3 | 5))?;
        let mut at = start
            + if version == 3 {
                locator::NONZERO_RECORD_REFERENCE
            } else {
                wide_locator::NONZERO_RECORD_REFERENCE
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
        if self.bytes.get(at) != Some(&0) {
            return None;
        }
        at += 1;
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
