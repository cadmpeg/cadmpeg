// SPDX-License-Identifier: Apache-2.0
//! Mirrors whose seed slots name fast-pattern carriers (§8.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::PatternSeeds;
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, LinearRun, PatternLayout, Spacing,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::UnitVector3;

use super::{
    carrier_seed_list, function_span, group_function_part, mirror_copy_entries, mirror_layout,
    mirror_seeds, named_of_class, pattern, read_pattern, run, CarrierSeedList, Seeds,
    FAST_PATTERN_FUNCTION, FAST_PATTERN_SEED_LAYOUT, PART_CLASS,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::Object;

const EPS_MIRROR_PARALLEL: f64 = 1e-6;
const EPS_MIRROR_AXIS: f64 = 1e-3;

pub(super) fn resolve(seeds: &Seeds<'_, '_>, stored: &[u32]) -> (Vec<u32>, Vec<(u32, u32)>) {
    let mut patterns = BTreeMap::new();
    let ids = stored
        .iter()
        .map(|&id| {
            if let Some(&group) = seeds.fast_patterns.get(&id) {
                patterns.insert(id, group);
                group
            } else {
                id
            }
        })
        .collect();
    (ids, patterns.into_iter().collect())
}

pub(super) fn read(
    seeds: &Seeds<'_, '_>,
    group: &Object<'_>,
    selection: PatternSeeds,
    patterns: &[(u32, u32)],
    plane: &Object<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let listed_ids = seeds.listed_ids;
    let (_, entries) = mirror_copy_entries(seeds.cluster, seeds.types, listed_ids, group)
        .ok_or_else(|| "the mirror of a pattern has no readable copy list".to_owned())?;
    let copies: BTreeSet<_> = entries.iter().map(|&(_, copy)| copy).collect();
    if copies.len() != entries.len() {
        return Err("the mirror copy list repeats a part".to_owned());
    }
    let layout = mirror_layout(seeds.listed, group, plane)?;
    let PatternLayout::Mirror(mirror) = &layout else {
        return Err("the mirror has no plane".to_owned());
    };
    let value = mirror
        .plane
        .resolved
        .as_ref()
        .ok_or_else(|| "the mirror has no plane placement".to_owned())?;
    for &(part, source_group) in patterns {
        let source_object = seeds
            .cluster
            .object(source_group)
            .ok_or_else(|| "the source group is absent".to_owned())?;
        let source = group_function_part(seeds.cluster, seeds.types, &source_object)?
            .filter(|carrier| carrier.function == FAST_PATTERN_FUNCTION && carrier.part.id == part)
            .ok_or_else(|| "the source pattern carrier does not read".to_owned())?;
        if entries.iter().filter(|&&(seed, _)| seed == part).count() != 1 {
            return Err("the mirror copy list repeats a pattern seed".to_owned());
        }
        let copy_id = entries
            .iter()
            .find_map(|&(seed, copy)| (seed == part).then_some(copy))
            .ok_or_else(|| "the copy list has no copy of the pattern".to_owned())?;
        let copy = named_of_class(
            seeds.cluster,
            seeds.types,
            copy_id,
            "pattern copy",
            PART_CLASS,
        )?;
        let (function, end) =
            function_span(&copy).ok_or_else(|| "the pattern copy has no function".to_owned())?;
        if function != FAST_PATTERN_FUNCTION {
            return Err("the pattern copy has another function".to_owned());
        }
        let CarrierSeedList::Seeds(starts) =
            carrier_seed_list(&copy, end, FAST_PATTERN_SEED_LAYOUT)
        else {
            return Err("the pattern copy seed list does not read".to_owned());
        };
        if starts.iter().all(|id| copies.contains(id)) {
            let read = read_pattern(seeds, &source_object, &source, losses);
            if !read.as_ref().is_ok_and(|read| {
                matches!(&read.operation, FeatureOperation::Pattern(pat) if matches!(pat.layout, PatternLayout::Linear(_)))
                    && read.normal.as_raw().dot(*value.normal.as_raw()).abs() <= EPS_MIRROR_PARALLEL
            }) {
                losses.push(SolidEdgeLossCode::FeatureMirrorLayoutAssumed.note(
                    "the copied fast pattern is read as a mirror image; its layout or plane relation is assumed",
                ));
            }
            continue;
        }
        let (stored, _) = mirror_seeds(group)?;
        if patterns.len() != 1 || stored.iter().copied().collect::<BTreeSet<_>>().len() != 1 {
            return Err(
                "the pattern copy starts at original seeds and the mirror has other seeds"
                    .to_owned(),
            );
        }
        let CarrierSeedList::Seeds(original) =
            carrier_seed_list(&source.part, source.end, FAST_PATTERN_SEED_LAYOUT)
        else {
            return Err("the original pattern seed list does not read".to_owned());
        };
        if original != starts {
            return Err("the copied pattern seed list differs from the original".to_owned());
        }
        let mut read = read_pattern(seeds, &source_object, &source, losses)?;
        let FeatureOperation::Pattern(pat) = &mut read.operation else {
            return Err("the source is not a pattern".to_owned());
        };
        pat.layout = mirrored_layout(&pat.layout, read.normal, value)?;
        return Ok(read.operation);
    }
    Ok(pattern(selection, layout))
}

fn mirrored_layout(
    layout: &PatternLayout,
    profile_normal: UnitVector3,
    plane: &PlaneValue,
) -> Result<PatternLayout, String> {
    let normal = *plane.normal.as_raw();
    if profile_normal.as_raw().dot(normal).abs() > EPS_MIRROR_PARALLEL {
        return Err("the mirror plane does not contain the profile normal".to_owned());
    }
    let mirrored = |run: &LinearRun| -> Result<LinearRun, String> {
        let direction = run
            .direction
            .resolved
            .as_ref()
            .ok_or_else(|| "the pattern direction is unresolved".to_owned())?
            .as_raw();
        let across = 2.0 * direction.dot(normal);
        let resolved = UnitVector3::normalized(Vector3::new(
            across.mul_add(-normal.x, direction.x),
            across.mul_add(-normal.y, direction.y),
            across.mul_add(-normal.z, direction.z),
        ))
        .ok_or_else(|| "the mirrored direction is invalid".to_owned())?;
        Ok(LinearRun {
            direction: Construction {
                resolved: Some(resolved),
                ..Construction::default()
            },
            run: run.run.clone(),
        })
    };
    match layout {
        PatternLayout::Linear(linear) => Ok(PatternLayout::Linear(LinearLayout {
            first: mirrored(&linear.first)?,
            second: linear.second.as_ref().map(mirrored).transpose()?,
            seed_only: linear.seed_only.clone(),
        })),
        PatternLayout::Circular(circular) => {
            let (
                Some(axis),
                Spacing::Pitch {
                    count: Some(count),
                    pitch: Some(Dimension::Literal(step)),
                },
            ) = (&circular.axis.resolved, &circular.angular.spacing)
            else {
                return Err("the circular pattern axis or angle is unresolved".to_owned());
            };
            let (on_axis, on_plane) = (axis.origin.get(), plane.origin.get());
            let distance = Vector3::new(
                on_axis.x - on_plane.x,
                on_axis.y - on_plane.y,
                on_axis.z - on_plane.z,
            )
            .dot(normal);
            if distance.abs() > EPS_MIRROR_AXIS {
                return Err("the mirror plane does not contain the pattern axis".to_owned());
            }
            let step = Angle::new(-step.get())
                .ok_or_else(|| "the mirrored angle is invalid".to_owned())?;
            Ok(PatternLayout::Circular(CircularLayout {
                axis: circular.axis.clone(),
                angular: run(count.clone(), Dimension::Literal(step)),
                radial: None,
                orientation: None,
            }))
        }
        _ => Err("the source pattern is not linear or circular".to_owned()),
    }
}
