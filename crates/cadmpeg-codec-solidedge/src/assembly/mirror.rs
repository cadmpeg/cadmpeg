// SPDX-License-Identifier: Apache-2.0
//! Assembly mirror copy features (`CLSID_JAssemblyCopyFeature`,
//! `docs/formats/solidedge.md` §9.16).
//!
//! A copy names its excluded seeds and its seed-to-result pairs. The part
//! plane and seed placement of each external reference determine the result
//! placement. Unread external references use the placed pair with an assumption.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{kinds, Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::assembly::{
    mirrored_placement, MirrorComponents, MirrorOrientation, MirrorPivot, MirrorResult,
    MirrorReversal,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, Picked, Picks, Selection, StepRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::transform::Transform;

use super::relations::Placements;
use crate::feature_list::feature_id;
use crate::layout::{
    assembly_copy_external as external, assembly_copy_header as header,
    assembly_copy_links as links, assembly_plane_header, assembly_plane_tail,
};
use crate::psm::{Cluster, Object, TypeTable};
use crate::reference_planes;
use crate::slots::unit_axis;
use crate::units::MM_PER_M;

const COPY_FEATURE_CLASS: &str = "CLSID_JAssemblyCopyFeature";
const REF_PLANE_CLASS: &str = "ReferencePlaneObject";
const EXT_REF_CLASS: &str = "CLSID_JExtRefObject";

/// Copy-feature kind word for an assembly mirror copy (§9.16).
const MIRROR_COPY_KIND: u32 = 3;
/// Leading zero bytes between the plane link and the excluded seed count (§9.16).
const HEADER_ZERO_BYTES: usize = 16;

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
// resource-cap: MAX_COPY_NAME_BYTES = 1
const MAX_COPY_NAME_BYTES: usize = 2 * MAX_COPY_NAME_UNITS;
// resource-cap: MAX_COPY_HEADER_END = 1
const MAX_COPY_HEADER_END: usize = header::LEN + MAX_COPY_NAME_BYTES;
const MIN_EXT_REF_LEN: usize = external::PART_PLANE_NORMAL + 24;

const FLAG_ROTATED: u32 = 0x4;
const COPY_FLAG: u8 = 1;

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
    let text_start = at.checked_add(8)?;
    let text_end = text_start.checked_add(REF_BLOCK_TEXT.len())?;
    if View::u32_le_at(bytes, at)? != REF_BLOCK_TAG
        || View::u32_le_at(bytes, at.checked_add(4)?)?
            != u32::try_from(REF_BLOCK_TEXT.len()).ok()?
        || bytes.get(text_start..text_end)? != REF_BLOCK_TEXT
        || View::u32_le_at(bytes, at.checked_add(28)?)? != REF_BLOCK_TARGET_TAG
    {
        return None;
    }
    let id = View::u32_le_at(bytes, at.checked_add(32)?)?;
    Some((id, end))
}

fn read_pair(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    let (seed, after_seed) = read_ref_block(bytes, 0)?;
    let copy = View::u32_le_at(bytes, after_seed)?;
    let external = View::u32_le_at(bytes, after_seed.checked_add(4)?)?;
    let (repeated, _) = read_ref_block(bytes, after_seed.checked_add(8)?)?;
    (repeated == copy).then_some((seed, copy, external))
}

struct Making {
    flags: u32,
    kind: u32,
    seed: Transform,
    point: [f64; 3],
    normal: [f64; 3],
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn reflect(normal: [f64; 3], vector: [f64; 3]) -> [f64; 3] {
    let along = 2.0 * dot(normal, vector);
    [
        vector[0] - along * normal[0],
        vector[1] - along * normal[1],
        vector[2] - along * normal[2],
    ]
}

fn read_making(bytes: &[u8]) -> Option<Making> {
    let flags = View::u32_le_at(bytes, external::FLAGS)?;
    let kind = View::u32_le_at(bytes, external::PART_PLANE_KIND)?;
    if *bytes.get(external::COPY_FLAG)? != COPY_FLAG {
        return None;
    }
    let seed = crate::placement::placement(
        bytes,
        external::ROTATION,
        external::TRANSLATION,
        external::UNIT,
    )
    .ok()?;
    let point = View::finite_f64s_le_at::<3>(bytes, external::PART_PLANE_POINT)?
        .map(|value| value * MM_PER_M);
    let normal = View::finite_f64s_le_at::<3>(bytes, external::PART_PLANE_NORMAL)?;
    if !point.iter().all(|value| value.is_finite())
        || unit_axis(Vector3::from(normal), EPS_AXIS).is_none()
    {
        return None;
    }
    Some(Making {
        flags,
        kind,
        seed,
        point,
        normal,
    })
}

impl Making {
    fn rotated(&self) -> bool {
        self.flags & FLAG_ROTATED != 0
    }

    fn orientation(&self) -> Option<MirrorOrientation> {
        let expected = match self.kind {
            0 => Some([0.0, 0.0, 1.0]),
            1 => Some([1.0, 0.0, 0.0]),
            2 => Some([0.0, 1.0, 0.0]),
            3 | 4 => None,
            _ => return None,
        };
        if expected.is_some_and(|axis| {
            axis.into_iter()
                .zip(self.normal)
                .any(|(expected, actual)| (expected - actual).abs() > EPS_AXIS)
        }) {
            return None;
        }
        let reversed = [MirrorReversal::X, MirrorReversal::Y, MirrorReversal::Z]
            .into_iter()
            .zip(self.normal)
            .find(|(_, component)| (component.abs() - 1.0).abs() <= EPS_AXIS)?
            .0;
        Some(MirrorOrientation::SeedAxes {
            reversed,
            about: (dot(self.normal, self.point).abs() <= EPS_MIRROR_MM)
                .then_some(MirrorPivot::Origin),
        })
    }

    fn gives(&self, plane: &PlaneValue, seed: Transform, stored: Transform) -> bool {
        let normal: [f64; 3] = Vector3::from(plane.normal).into();
        let origin: [f64; 3] = plane.origin.get().into();
        let seed = seed.affine_rows();
        let turned = |vector| seed.map(|row| dot([row[0], row[1], row[2]], vector));
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let columns = axes.map(|axis| reflect(normal, turned(reflect(self.normal, axis))));
        let offset = 2.0 * dot(self.normal, self.point);
        let image = turned(self.normal.map(|value| offset * value));
        let from_plane = [
            image[0] + seed[0][3] - origin[0],
            image[1] + seed[1][3] - origin[1],
            image[2] + seed[2][3] - origin[2],
        ];
        let reflected = reflect(normal, from_plane);
        let rows = [
            [
                columns[0][0],
                columns[1][0],
                columns[2][0],
                reflected[0] + origin[0],
            ],
            [
                columns[0][1],
                columns[1][1],
                columns[2][1],
                reflected[1] + origin[1],
            ],
            [
                columns[0][2],
                columns[1][2],
                columns[2][2],
                reflected[2] + origin[2],
            ],
        ];
        Transform::affine(rows)
            .is_some_and(|expected| stored.agrees_with(expected, EPS_MIRROR_MM, EPS_MIRROR_ROT))
    }
}

fn inferred_orientation(
    plane: &PlaneValue,
    seed: Transform,
    stored: Transform,
) -> Option<MirrorOrientation> {
    let origin = Some(MirrorPivot::Origin);
    [
        (MirrorReversal::X, origin),
        (MirrorReversal::Y, origin),
        (MirrorReversal::Z, origin),
        (MirrorReversal::All, origin),
        (MirrorReversal::X, None),
        (MirrorReversal::Y, None),
        (MirrorReversal::Z, None),
    ]
    .into_iter()
    .find_map(|(reversed, about)| {
        let orientation = MirrorOrientation::SeedAxes { reversed, about };
        let expected = mirrored_placement(plane, Some(&orientation), seed, stored)?;
        stored
            .agrees_with(expected, EPS_MIRROR_MM, EPS_MIRROR_ROT)
            .then_some(orientation)
    })
}

fn object_list(values: impl IntoIterator<Item = u32>) -> NativeOption {
    NativeOption::List(
        values
            .into_iter()
            .map(|value| NativeOption::Integer(Dimension::Literal(i64::from(value))))
            .collect(),
    )
}

fn part_plane_options(options: &mut NativeOptions, copy: u32, making: &Making) -> Option<()> {
    for (name, value) in [
        (
            "flags",
            NativeOption::Integer(Dimension::Literal(i64::from(making.flags))),
        ),
        (
            "part-plane-kind",
            NativeOption::Integer(Dimension::Literal(i64::from(making.kind))),
        ),
        (
            "mode",
            NativeOption::text(if making.rotated() {
                "rotated"
            } else {
                "mirrored"
            }),
        ),
        (
            "part-plane-point-mm",
            NativeOption::Point(FinitePoint3::new(Point3::from(making.point))?),
        ),
        (
            "part-plane-normal",
            NativeOption::Vector(FiniteVector3::new(Vector3::from(making.normal))?),
        ),
    ] {
        if let Some(key) = CodecName::new(
            &cadmpeg_ir::codec_id!("solidedge"),
            &format!("result-{copy}-{name}"),
        ) {
            options.insert(key, value);
        }
    }
    Some(())
}

fn mirror_plane(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
) -> Option<Construction<kinds::Plane>> {
    let object = cluster.object(id)?;
    match types.class_name(object.form, object.flags)? {
        REF_PLANE_CLASS => reference_planes::plane(&object).ok(),
        "JAsmRefPlane" | "CLSID_JAsmRefPlane" => {
            let bytes = object.bytes;
            if View::u32_le_at(bytes, assembly_plane_header::TAG)?
                != assembly_plane_header::TAG_VALUE
            {
                return None;
            }
            let (name, end) = crate::counted_span(bytes, assembly_plane_header::NAME_UNITS, 2)?;
            if name.len() > MAX_COPY_NAME_BYTES {
                return None;
            }
            let tail = bytes.get(end..end.checked_add(assembly_plane_tail::LEN)?)?;
            if tail.get(..assembly_plane_tail::HEADER_VALUE.len())?
                != assembly_plane_tail::HEADER_VALUE
            {
                return None;
            }
            let point = View::finite_f64s_le_at::<3>(tail, assembly_plane_tail::POINT)?;
            let normal = View::finite_f64s_le_at::<3>(tail, assembly_plane_tail::NORMAL)?;
            let x_axis = View::finite_f64s_le_at::<3>(tail, assembly_plane_tail::X_AXIS)?;
            if unit_axis(Vector3::from(normal), EPS_AXIS).is_none()
                || unit_axis(Vector3::from(x_axis), EPS_AXIS).is_none()
                || dot(normal, x_axis).abs() > EPS_AXIS
            {
                return None;
            }
            let plane = PlaneValue {
                origin: FinitePoint3::new(Point3::from(point.map(|value| value * MM_PER_M)))?,
                normal: UnitVector3::normalized(Vector3::from(normal))?,
                x_axis: UnitVector3::normalized(Vector3::from(x_axis))?,
            };
            Some(Construction::new(Vec::new(), Some(plane)))
        }
        _ => None,
    }
}

fn component_pick(step: StepRef) -> Picked {
    Picked::component(OccurrencePath(vec![PathStep::new(step)]))
}

fn read_mirror(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    object: &Object<'_>,
) -> Option<DecodedMirror> {
    let bytes = object.bytes;
    let (name, end) = crate::counted_utf16(bytes, header::NAME_UNITS)?;
    if end > MAX_COPY_HEADER_END {
        return None;
    }
    let reference = View::u32_le_at(bytes, end.checked_add(links::REFERENCE)?)?;
    let linked = match View::u32_le_at(bytes, end.checked_add(links::KIND)?)? {
        MIRROR_COPY_KIND => false,
        2 => {
            cluster.object_of_class(types, reference, "CLSID_JAssemblyCopyReference")?;
            true
        }
        _ => return None,
    };
    let plane_id = View::u32_le_at(bytes, end.checked_add(links::PLANE)?)?;
    let plane_construction = mirror_plane(cluster, types, plane_id)?;
    let plane_value: PlaneValue = plane_construction.resolved.clone()?;
    let zeros_start = end.checked_add(links::PLANE)?.checked_add(4)?;
    let count_at = end.checked_add(links::EXCLUDED_COUNT)?;
    if bytes.get(zeros_start..count_at)? != [0_u8; HEADER_ZERO_BYTES] {
        return None;
    }
    let (excluded, pairs_at) = crate::counted_span(bytes, count_at, REF_BLOCK_LEN)?;
    let excluded = excluded
        .chunks_exact(REF_BLOCK_LEN)
        .map(|entry| read_ref_block(entry, 0).map(|(id, _)| id))
        .collect::<Option<Vec<_>>>()?;
    let (pairs, _) = crate::counted_span(bytes, pairs_at, PAIR_ENTRY_LEN)?;
    if pairs.is_empty() {
        return None;
    }
    let pair_count = pairs.len().checked_div(PAIR_ENTRY_LEN)?;
    let mut seed_ids = Vec::new();
    let mut copy_ids = Vec::new();
    let mut seed_picks = Vec::new();
    let mut results = Vec::new();
    let mut native_options = NativeOptions::new();
    native_options.insert(
        cadmpeg_ir::codec_name!("solidedge:copy-reference-object"),
        NativeOption::Integer(Dimension::Literal(i64::from(reference))),
    );
    native_options.insert(
        cadmpeg_ir::codec_name!("solidedge:mirror-plane-object"),
        NativeOption::Integer(Dimension::Literal(i64::from(plane_id))),
    );
    native_options.insert(
        cadmpeg_ir::codec_name!("solidedge:excluded-seed-objects"),
        object_list(excluded),
    );
    let mut inferred = Vec::new();
    let mut pending = Vec::new();
    let mut native_seeds = Vec::new();
    let mut unread_results = Vec::new();
    let entries: Vec<_> = pairs.chunks_exact(PAIR_ENTRY_LEN).map(read_pair).collect();
    let mut seed_counts = BTreeMap::<u32, usize>::new();
    let mut copy_counts = BTreeMap::<u32, usize>::new();
    for &(seed, copy, _) in entries.iter().flatten() {
        let seed_count = seed_counts.entry(seed).or_default();
        *seed_count = seed_count.checked_add(1)?;
        let copy_count = copy_counts.entry(copy).or_default();
        *copy_count = copy_count.checked_add(1)?;
    }
    for (bytes, entry) in pairs.chunks_exact(PAIR_ENTRY_LEN).zip(entries) {
        let Some((seed_id, copy_id, ext_ref_id)) = entry else {
            unread_results.push(View::u32_le_at(bytes, REF_BLOCK_LEN)?);
            continue;
        };
        if (!linked && seed_id == copy_id)
            || seed_counts.get(&seed_id) != Some(&1)
            || copy_counts.get(&copy_id) != Some(&1)
        {
            unread_results.push(copy_id);
            continue;
        }
        let read_result = || {
            let seed_placed = if linked {
                None
            } else {
                Some(placements.get(&seed_id)?)
            };
            let seed_transform = seed_placed
                .map(|seed| seed.transform.as_ref().copied())
                .transpose()
                .ok()?;
            let copy_placed = placements.get(&copy_id)?;
            let copy_transform = *copy_placed.transform.as_ref().ok()?;
            let site_opposite = seed_placed.map(|seed| seed.site != copy_placed.site);
            let external = cluster.object_of_class(types, ext_ref_id, EXT_REF_CLASS);
            let making = match external {
                Some(object) if object.bytes.len() >= MIN_EXT_REF_LEN => {
                    Some(read_making(object.bytes)?)
                }
                _ => None,
            };
            let (orientation, opposite_hand) = if let Some(making) = &making {
                let seed = seed_transform.unwrap_or(making.seed);
                if site_opposite.is_some_and(|opposite| making.rotated() == opposite)
                    || !making.seed.agrees_with(seed, EPS_MIRROR_MM, EPS_MIRROR_ROT)
                    || !making.gives(&plane_value, seed, copy_transform)
                {
                    return None;
                }
                (making.orientation()?, !making.rotated())
            } else {
                (
                    inferred_orientation(&plane_value, seed_transform?, copy_transform)?,
                    site_opposite?,
                )
            };
            Some((seed_placed, copy_placed, orientation, opposite_hand, making))
        };
        let Some((seed_placed, copy_placed, orientation, opposite_hand, making)) = read_result()
        else {
            unread_results.push(copy_id);
            continue;
        };
        if let Some(making) = &making {
            if part_plane_options(&mut native_options, copy_id, making).is_none() {
                unread_results.push(copy_id);
                continue;
            }
        } else {
            inferred.push(copy_id);
        }
        if matches!(orientation, MirrorOrientation::SeedAxes { about: None, .. }) {
            pending.push(copy_id);
        }
        let step = if let Some(seed) = seed_placed {
            seed_ids.push(seed_id);
            StepRef::Occurrence(seed.occurrence.clone())
        } else {
            native_seeds.push(seed_id);
            StepRef::Native(NativeName {
                codec: cadmpeg_ir::codec_id!("solidedge"),
                value: NativeNameValue::Integers(vec![i64::from(reference), i64::from(seed_id)]),
            })
        };
        copy_ids.push(copy_id);
        seed_picks.push(component_pick(step));
        results.push(MirrorResult {
            orientation: (!opposite_hand).then_some(orientation),
            ..MirrorResult::new(copy_placed.occurrence.clone())
        });
    }
    if results.is_empty() {
        return None;
    }
    let incomplete = !pending.is_empty() || !native_seeds.is_empty() || !unread_results.is_empty();
    let mut source_settings = NativeOptions::new();
    if !unread_results.is_empty() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("solidedge:native-result-objects"),
            object_list(unread_results),
        );
    }
    if !inferred.is_empty() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("solidedge:inferred-result-objects"),
            object_list(inferred),
        );
    }
    if !native_seeds.is_empty() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("solidedge:native-seed-objects"),
            object_list(native_seeds),
        );
    }
    if !pending.is_empty() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("solidedge:unstated-pivot-result-objects"),
            object_list(pending),
        );
    }
    let seeds: OrderedSelection =
        Selection::new(Anchor::Input, Picks::Named(Members::new(seed_picks).ok()?));
    let feature = Feature {
        name: (!name.is_empty()).then_some(name),
        unstated: incomplete.then_some(cadmpeg_ir::topology::Unstated::Members),
        ..Feature::new(
            feature_id(object.id),
            FeatureDefinition::new(FeatureOperation::MirrorComponents(Box::new(
                MirrorComponents {
                    results,
                    native_options,
                    source_settings,
                    ..MirrorComponents::new(seeds, plane_construction)
                },
            ))),
        )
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
    let mut ordered = Vec::new();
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
    let mut features = Vec::new();
    for item in ordered {
        created_copies.extend(item.copies);
        features.push(item.feature);
    }
    super::push_timeline_container(
        ir,
        root,
        cadmpeg_ir::identity_key!("assembly-mirrors"),
        features,
    );
    created_copies
}

#[cfg(test)]
mod tests;
