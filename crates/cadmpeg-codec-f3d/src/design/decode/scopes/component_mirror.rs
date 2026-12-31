// SPDX-License-Identifier: Apache-2.0
//! The component-mirror item of a `DerivedInstance` scope: the occurrence
//! that the step copies, and the mirror plane.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::operands::entity_selections::record_identity_value_at;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::occurrence_path::{
    parse_path_keys, parse_wrapper_path, PATH_WRAPPER_TYPE_GUID, PATH_WRAPPER_VERSION,
    TYPED_OCCURRENCE_PATH_VERSION,
};
use crate::design::decode::placement_construction::{behind_properties, frame_and_base};
use crate::layout::{
    component_mirror_item_prefix as item, derived_instance_reference as plain_reference,
    indexed_design_record_header as header, sketch_item_placement_base as base,
    sketch_item_placement_path as selection,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN;
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentMirrorPlane, DesignComponentMirrorStep, DesignDerivedInstanceConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const ITEM_TYPE_GUID: &str = "71BBEDD5-81F8-4585-816B-05908C207204";
const PLACEMENT_TYPE_GUID: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
const PLANE_SELECTION_TYPE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const IDENTITY_TYPE_GUID: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";

/// The two widths of a same-segment reference.
const REFERENCE_WIDTHS: [usize; 2] = [plain_reference::LEN, TYPED_LOCAL_REFERENCE_LEN];
/// The u32 discriminator and the two zero bytes that close an operand-path
/// locator after its wrapper reference.
const LOCATOR_TAIL: usize = 6;

/// The step that `scope` is of a component-mirror item, where the prologue
/// reference of `construction` names one.
pub(super) fn step(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    construction: &DesignDerivedInstanceConstruction,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignComponentMirrorStep>, CodecError> {
    let reader = Reader {
        bytes,
        records,
        types,
    };
    let mirror = construction.reference.target;
    if !reader.registered(mirror, ITEM_TYPE_GUID) {
        return Ok(None);
    }
    let primary = construction.primary_reference.target;
    let mut locators = construction
        .auxiliary_pairs
        .iter()
        .filter(|pair| pair.relation.target == primary)
        .map(|pair| pair.auxiliary.target);
    let seed_path = match (locators.next(), locators.next()) {
        (Some(locator), None) => match reader.path(locator, scope.record_index) {
            Some(Ok(keys)) => keys,
            Some(Err(path)) => {
                losses.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
                    "{}: path record {path} is not read; the seed of the component mirror is not stated",
                    scope.id
                )));
                Vec::new()
            }
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    let retained = seed_path.iter().try_fold(0_usize, |sum, key| {
        sum.checked_add(key.as_str().len())?
            .checked_add(std::mem::size_of::<DesignOccurrenceKey>())
    });
    ctx.retain_bytes(
        u64_from_index(
            retained
                .ok_or_else(|| CodecError::malformed("F3D mirror seed path storage overflows"))?,
        ),
        "F3D component-mirror seed path",
    )?;
    Ok(Some(DesignComponentMirrorStep {
        seed_path,
        plane: reader.plane(mirror),
    }))
}

struct Reader<'a> {
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    types: &'a StreamTypes<'a>,
}

impl<'a> Reader<'a> {
    fn registered(&self, record: u64, guid: &str) -> bool {
        self.types
            .get(record)
            .is_some_and(|(stored, _)| stored.eq_ignore_ascii_case(guid))
    }

    /// The one value that `parse` reads from a frame of `record`, where the
    /// type table lists the record under `guid`.
    fn read<T>(&self, record: u64, guid: &str, parse: impl Fn(&'a [u8]) -> Option<T>) -> Option<T> {
        if !self.registered(record, guid) {
            return None;
        }
        let mut found = None;
        for &start in self.records.offsets(u32::try_from(record).ok()?) {
            let end = self
                .records
                .next_offset(start.checked_add(1)?)
                .unwrap_or(self.bytes.len());
            let Some(value) = self.bytes.get(start..end).and_then(&parse) else {
                continue;
            };
            if found.replace(value).is_some() {
                return None;
            }
        }
        found
    }

    /// The occurrence keys of the path that the operand-path locator
    /// `locator` of the scope `scope` names, outermost first, or the path
    /// record that is not read.
    fn path(&self, locator: u64, scope: u32) -> Option<Result<Vec<DesignOccurrenceKey>, u32>> {
        let wrapper = self.read(locator, WIDE_PATH_LOCATOR_TYPE_GUID, |frame| {
            locator_wrapper(frame, scope)
        })?;
        (self.types.get(wrapper)?.1 == PATH_WRAPPER_VERSION).then_some(())?;
        let path = self.read(wrapper, PATH_WRAPPER_TYPE_GUID, parse_wrapper_path)?;
        (self.types.get(u64::from(path))?.1 == TYPED_OCCURRENCE_PATH_VERSION).then_some(())?;
        self.registered(u64::from(path), TYPED_OCCURRENCE_PATH_TYPE_GUID)
            .then(|| {
                self.read(u64::from(path), TYPED_OCCURRENCE_PATH_TYPE_GUID, |frame| {
                    parse_path_keys(frame).map(|(keys, _)| keys)
                })
                .ok_or(path)
            })
    }

    fn plane(&self, mirror: u64) -> Option<DesignComponentMirrorPlane> {
        let placement = self.read(mirror, ITEM_TYPE_GUID, |frame| {
            let members = behind_properties(View::over_retained(frame))?;
            reference(members.unread(), &mut 0)
        })?;
        let (_, version) = self.types.get(placement)?;
        let (selected, placement) = self.read(placement, PLACEMENT_TYPE_GUID, |frame| {
            plane_placement(frame, version, mirror)
        })?;
        let identity = self
            .read(selected, PLANE_SELECTION_TYPE_GUID, |frame| {
                zero_run(frame)?;
                reference(frame, &mut { selection::FIRST_TRACKED_IDENTITY })
            })
            .and_then(|record| self.read(record, IDENTITY_TYPE_GUID, tracked_identity));
        Some(DesignComponentMirrorPlane {
            selection_record_index: u32::try_from(selected).ok()?,
            identity,
            placement,
        })
    }
}

fn zero_run(frame: &[u8]) -> Option<()> {
    (frame.get(header::LEN..item::PLACEMENT)? == [0; 10]).then_some(())
}

fn reference(frame: &[u8], at: &mut usize) -> Option<u64> {
    let stored = cadmpeg_f3d_native::bytes::take_reference(frame, at)?;
    let (target, _) = stored.local()?;
    Some(target)
}

/// The wrapper that an operand-path locator of `scope` names. The backlink to
/// the scope and the wrapper reference close each form of the locator.
fn locator_wrapper(frame: &[u8], scope: u32) -> Option<u64> {
    REFERENCE_WIDTHS.into_iter().find_map(|width| {
        let mut at = frame
            .len()
            .checked_sub(LOCATOR_TAIL.checked_add(width.checked_mul(2)?)?)?;
        if reference(frame, &mut at)? != u64::from(scope) {
            return None;
        }
        let target = reference(frame, &mut at)?;
        (at.checked_add(LOCATOR_TAIL)? == frame.len()).then_some(target)
    })
}

/// The plane selection and the frame of `frame`, the placement of the item
/// `mirror` in type version `version`.
fn plane_placement(
    frame: &[u8],
    version: u32,
    mirror: u64,
) -> Option<(u64, SketchPlacementMatrix)> {
    let (placement, base) = frame_and_base(View::over_retained(frame), version)?;
    let base = base.unread();
    if View::u32_le_at(base, base::BASE_MARKER)? != base::BASE_MARKER_VALUE {
        return None;
    }
    let selected = reference(base, &mut { base::PLACEMENT_PATH })?;
    let owned = REFERENCE_WIDTHS.into_iter().any(|width| {
        base.len()
            .checked_sub(width)
            .is_some_and(|mut at| reference(base, &mut at) == Some(mirror) && at == base.len())
    });
    owned.then_some((selected, placement))
}

/// The identity of the 29-byte tracked entity identity, which stores no
/// secondary identity.
fn tracked_identity(frame: &[u8]) -> Option<u64> {
    View::u64_le_at(frame, record_identity_value_at(frame, 0, frame.len())?)
}

#[cfg(test)]
mod tests;
