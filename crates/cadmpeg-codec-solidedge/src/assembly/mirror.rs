// SPDX-License-Identifier: Apache-2.0
//! Assembly mirror copy features (`CLSID_JAssemblyCopyFeature`,
//! `docs/formats/solidedge.md` §9.16).
//!
//! Each `CLSID_JAssemblyCopyFeature` with mirror kind `3`, a readable
//! `ReferencePlaneObject` mirror plane, valid `(seed, copy, ext_ref)` entries,
//! a confirmed reversal axis in each `CLSID_JExtRefObject`, and exact geometric
//! placement agreement via [`mirrored_placement`] projects as a typed
//! [`MirrorComponents`] feature in dependency order. Unmatched copy features
//! are left for [`crate::features`] to retain as native operations.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::assembly::{
    mirrored_placement, MirrorComponents, MirrorOrientation, MirrorPivot, MirrorResult,
    MirrorReversal,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, PickContext, PickTarget, Picked,
    Picks, Selection, StepRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};

use super::relations::Placements;
use crate::features::feature_id;
use crate::layout::{assembly_copy_header as header, assembly_copy_links as links};
use crate::psm::{Cluster, Object, TypeTable};
use crate::reference_planes;

const COPY_FEATURE_CLASS: &str = "CLSID_JAssemblyCopyFeature";
const REF_PLANE_CLASS: &str = "ReferencePlaneObject";
const EXT_REF_CLASS: &str = "CLSID_JExtRefObject";

/// Copy-feature kind word for an assembly mirror copy (§9.16).
const MIRROR_COPY_KIND: u32 = 3;
/// Leading zero bytes between the plane link and the context reference count (§9.16).
const HEADER_ZERO_BYTES: usize = 16;
const CONTEXT_COUNT_OFFSET: usize = links::PLANE + 4 + HEADER_ZERO_BYTES;

/// Tag and UTF-16LE byte length of a `"References"` block (§9.16).
const REF_BLOCK_TAG: u32 = 2;
const REF_BLOCK_TARGET_TAG: u32 = 4;
const REF_BLOCK_TEXT: [u8; 20] = [
    b'R', 0, b'e', 0, b'f', 0, b'e', 0, b'r', 0, b'e', 0, b'n', 0, b'c', 0, b'e', 0, b's', 0,
];
const REF_BLOCK_LEN: usize = 4 + 4 + REF_BLOCK_TEXT.len() + 4 + 4;
const PAIR_ENTRY_LEN: usize = REF_BLOCK_LEN + 4 + 4 + REF_BLOCK_LEN;

// resource-cap: MAX_COPY_NAME_UNITS = 1
const MAX_COPY_NAME_UNITS: usize = 512;

/// Offsets inside a mirror-copy `CLSID_JExtRefObject` (§9.16).
const EXT_REF_MODE: usize = 56;
const EXT_REF_MODE_OPPOSITE_HAND: u32 = 1;
const EXT_REF_MODE_ROTATED_COPY: u32 = 5;
const EXT_REF_ROTATION: usize = 68;
const EXT_REF_TRANSLATION: usize = 140;
const EXT_REF_UNIT: usize = 164;
const EXT_REF_COPY_FLAG: usize = 172;
const EXT_REF_COPY_FLAG_VALUE: u8 = 1;
const EXT_REF_AXIS_CODE: usize = 175;
const EXT_REF_AXIS_VECTOR: usize = 203;
const EXT_REF_MIN_LEN: usize = EXT_REF_AXIS_VECTOR + 24;

const EPS_AXIS: f64 = 1e-6;
const EPS_MIRROR_ROT: f64 = 1e-4;
const EPS_MIRROR_MM: f64 = 1e-3;

struct DecodedMirror {
    object: u32,
    seeds: Vec<u32>,
    copies: Vec<u32>,
    feature: Feature,
}

fn read_ref_block(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let end = at.checked_add(REF_BLOCK_LEN)?;
    if end > bytes.len() {
        return None;
    }
    if View::u32_le_at(bytes, at)? != REF_BLOCK_TAG
        || View::u32_le_at(bytes, at + 4)? != u32::try_from(REF_BLOCK_TEXT.len()).ok()?
        || bytes.get(at + 8..at + 8 + REF_BLOCK_TEXT.len())? != REF_BLOCK_TEXT
        || View::u32_le_at(bytes, at + 28)? != REF_BLOCK_TARGET_TAG
    {
        return None;
    }
    let id = View::u32_le_at(bytes, at + 32)?;
    Some((id, end))
}

fn read_ext_ref_reversal(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    ext_ref_id: u32,
    seed_transform: cadmpeg_ir::transform::Transform,
) -> Option<(MirrorReversal, bool)> {
    let object = cluster.object(ext_ref_id)?;
    if types.class_name(object.form, object.flags) != Some(EXT_REF_CLASS) {
        return None;
    }
    let bytes = object.bytes;
    if bytes.len() < EXT_REF_MIN_LEN {
        return None;
    }
    let opposite_hand = match View::u32_le_at(bytes, EXT_REF_MODE)? {
        EXT_REF_MODE_ROTATED_COPY => false,
        EXT_REF_MODE_OPPOSITE_HAND => true,
        _ => return None,
    };
    let stored_seed =
        super::placement(bytes, EXT_REF_ROTATION, EXT_REF_TRANSLATION, EXT_REF_UNIT).ok()?;
    if !stored_seed.agrees_with(seed_transform, EPS_MIRROR_MM, EPS_MIRROR_ROT) {
        return None;
    }
    if *bytes.get(EXT_REF_COPY_FLAG)? != EXT_REF_COPY_FLAG_VALUE {
        return None;
    }
    let (reversed, expected_axis) = match View::u32_le_at(bytes, EXT_REF_AXIS_CODE)? {
        0 => (MirrorReversal::Z, [0.0, 0.0, 1.0]),
        1 => (MirrorReversal::X, [1.0, 0.0, 0.0]),
        2 => (MirrorReversal::Y, [0.0, 1.0, 0.0]),
        _ => return None,
    };
    let axis = View::finite_f64s_le_at::<3>(bytes, EXT_REF_AXIS_VECTOR)?;
    if (0..3).any(|index| (axis[index] - expected_axis[index]).abs() > EPS_AXIS) {
        return None;
    }
    Some((reversed, opposite_hand))
}

fn component_pick(occurrence: &OccurrenceId) -> Picked {
    Picked {
        target: PickTarget::Component,
        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence.clone()),
            configuration: None,
        }]))),
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn read_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    object: &Object<'_>,
) -> Option<DecodedMirror> {
    let bytes = object.bytes;
    let count = usize::try_from(View::u32_le_at(bytes, header::NAME_UNITS)?).ok()?;
    if count > MAX_COPY_NAME_UNITS {
        return None;
    }
    let byte_len = count.checked_mul(2)?;
    let end = header::LEN.checked_add(byte_len)?;
    let raw = bytes.get(header::LEN..end)?;
    let units = raw
        .chunks_exact(2)
        .map(|chunk| View::u16_le_at(chunk, 0))
        .collect::<Option<Vec<_>>>()?;
    let name = String::from_utf16(&units).ok()?;
    if View::u32_le_at(bytes, end)? != MIRROR_COPY_KIND {
        return None;
    }
    let plane_id = View::u32_le_at(bytes, end.checked_add(links::PLANE)?)?;
    let plane_object = cluster.object(plane_id)?;
    if types.class_name(plane_object.form, plane_object.flags) != Some(REF_PLANE_CLASS) {
        return None;
    }
    let plane_construction = reference_planes::plane(&plane_object).ok()?;
    let plane_value: PlaneValue = plane_construction.resolved.clone()?;
    let zeros_start = end.checked_add(links::PLANE + 4)?;
    let count_at = end.checked_add(CONTEXT_COUNT_OFFSET)?;
    if bytes.get(zeros_start..count_at)? != [0_u8; HEADER_ZERO_BYTES] {
        return None;
    }
    let context_count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut cursor = count_at.checked_add(4)?;
    if context_count > bytes.len().checked_sub(cursor)? / REF_BLOCK_LEN {
        return None;
    }
    for _ in 0..context_count {
        let (_, next) = read_ref_block(bytes, cursor)?;
        cursor = next;
    }
    let pair_count = usize::try_from(View::u32_le_at(bytes, cursor)?).ok()?;
    cursor = cursor.checked_add(4)?;
    if pair_count == 0 || pair_count > bytes.len().checked_sub(cursor)? / PAIR_ENTRY_LEN {
        return None;
    }
    let mut seed_ids = Vec::with_capacity(pair_count);
    let mut copy_ids = Vec::with_capacity(pair_count);
    let mut seed_picks = Vec::with_capacity(pair_count);
    let mut results = Vec::with_capacity(pair_count);
    let mut seen_seeds = BTreeSet::new();
    let mut seen_copies = BTreeSet::new();
    for _ in 0..pair_count {
        let (seed_id, after_seed) = read_ref_block(bytes, cursor)?;
        let copy_id = View::u32_le_at(bytes, after_seed)?;
        let ext_ref_id = View::u32_le_at(bytes, after_seed.checked_add(4)?)?;
        let (copy_repeat, next) = read_ref_block(bytes, after_seed.checked_add(8)?)?;
        cursor = next;
        if copy_repeat != copy_id
            || seed_id == copy_id
            || !seen_seeds.insert(seed_id)
            || !seen_copies.insert(copy_id)
        {
            return None;
        }
        let seed_placed = placements.get(&seed_id)?;
        let copy_placed = placements.get(&copy_id)?;
        let seed_transform = *seed_placed.transform.as_ref().ok()?;
        let copy_transform = *copy_placed.transform.as_ref().ok()?;
        let (reversed, opposite_hand) =
            read_ext_ref_reversal(cluster, types, ext_ref_id, seed_transform)?;
        if opposite_hand != (seed_placed.site != copy_placed.site) {
            return None;
        }
        let orientation = MirrorOrientation::SeedAxes {
            reversed,
            about: Some(MirrorPivot::Origin),
        };
        let expected = mirrored_placement(
            &plane_value,
            Some(&orientation),
            seed_transform,
            copy_transform,
        )?;
        if !copy_transform.agrees_with(expected, EPS_MIRROR_MM, EPS_MIRROR_ROT) {
            return None;
        }
        seed_ids.push(seed_id);
        copy_ids.push(copy_id);
        seed_picks.push(component_pick(&seed_placed.occurrence));
        results.push(MirrorResult {
            occurrence: copy_placed.occurrence.clone(),
            orientation: (!opposite_hand).then_some(orientation),
        });
    }
    let seeds: OrderedSelection = Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(seed_picks).ok()?),
        native: None,
    };
    let feature = Feature {
        id: feature_id(object.id),
        name: (!name.is_empty()).then_some(name),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
                seeds,
                plane: plane_construction,
                results,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    };
    Some(DecodedMirror {
        object: object.id,
        seeds: seed_ids,
        copies: copy_ids,
        feature,
    })
}

/// Topologically order mirrors so any mirror that uses a copy created by
/// another mirror appears after its creator, breaking ties by object ID.
fn order_mirrors(decoded: Vec<DecodedMirror>) -> Vec<DecodedMirror> {
    let mut by_id: BTreeMap<u32, DecodedMirror> = BTreeMap::new();
    let mut copy_owner: BTreeMap<u32, u32> = BTreeMap::new();
    let mut conflicting_features = BTreeSet::new();
    for item in decoded {
        let mut conflict = false;
        for &copy_id in &item.copies {
            if let Some(&prev) = copy_owner.get(&copy_id) {
                conflicting_features.insert(prev);
                conflict = true;
            }
        }
        if conflict {
            conflicting_features.insert(item.object);
        } else {
            for &copy_id in &item.copies {
                copy_owner.insert(copy_id, item.object);
            }
        }
        by_id.insert(item.object, item);
    }
    for bad in conflicting_features {
        by_id.remove(&bad);
    }
    let active_owners: BTreeMap<u32, u32> = by_id
        .values()
        .flat_map(|item| {
            item.copies
                .iter()
                .map(move |&copy_id| (copy_id, item.object))
        })
        .collect();
    let mut in_degree: BTreeMap<u32, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for item in by_id.values() {
        let mut deps = BTreeSet::new();
        for &seed_id in &item.seeds {
            if let Some(&owner) = active_owners.get(&seed_id) {
                deps.insert(owner);
            }
        }
        in_degree.insert(item.object, deps.len());
        for dep in deps {
            dependents.entry(dep).or_default().push(item.object);
        }
    }
    let mut ready: BTreeSet<u32> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| (deg == 0).then_some(id))
        .collect();
    let mut ordered = Vec::with_capacity(by_id.len());
    while let Some(id) = ready.pop_first() {
        if let Some(item) = by_id.remove(&id) {
            ordered.push(item);
        }
        if let Some(next_ids) = dependents.get(&id) {
            for &next_id in next_ids {
                if let Some(deg) = in_degree.get_mut(&next_id) {
                    if let Some(remaining) = deg.checked_sub(1) {
                        *deg = remaining;
                        if remaining == 0 {
                            ready.insert(next_id);
                        }
                    }
                }
            }
        }
    }
    ordered
}

/// Project verified assembly mirror copy features into `ir` and return the set
/// of occurrence object identifiers created by those mirrors.
pub(super) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    root: &ProductDefinitionId,
    ir: &mut CadIr,
) -> BTreeSet<u32> {
    let decoded: Vec<DecodedMirror> = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(COPY_FEATURE_CLASS))
        .filter_map(|object| read_mirror(cluster, types, placements, &object))
        .collect();
    let ordered = order_mirrors(decoded);
    if ordered.is_empty() {
        return BTreeSet::new();
    }
    let mut created_copies = BTreeSet::new();
    let mut features = Vec::with_capacity(ordered.len());
    for item in ordered {
        created_copies.extend(item.copies);
        features.push(item.feature);
    }
    let id = ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
        cadmpeg_ir::identity_key!("assembly-mirrors"),
    ));
    ir.design.containers.push(Container::Ordered {
        id: id.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    ir.scope_entry(root).roots.push(id);
    ir.design.features.extend(features);
    created_copies
}

#[cfg(test)]
mod tests;
