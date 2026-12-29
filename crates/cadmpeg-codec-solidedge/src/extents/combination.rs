// SPDX-License-Identifier: Apache-2.0
//! The settled cutout region rules of §5.3.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::CadIr;

use crate::psm::{Cluster, TypeTable};
use crate::sketches::{profile_is_closed_complete, profile_side_curves, sketch_of_profile};

pub(super) fn settled(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    function: &str,
    profiles: &[u32],
) -> bool {
    function == "JMCutoutFunction" && classify(ir, cluster, types, profiles).unwrap_or(false)
}

fn classify(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    profiles: &[u32],
) -> Option<bool> {
    let sketch = sketch_of_profile(ir, *profiles.first()?)?.id.clone();
    let mut curves = Vec::new();
    let mut profile_of = BTreeMap::new();
    for (index, profile) in profiles.iter().enumerate() {
        if sketch_of_profile(ir, *profile)?.id != sketch
            || !profile_is_closed_complete(cluster, types, *profile)
        {
            return None;
        }
        let own = profile_side_curves(cluster, types, *profile).ok()?;
        if own.unread {
            return None;
        }
        for (member, curve) in own.curves {
            match curve {
                PlanarCurve::Point(_) => continue,
                PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => {
                }
                _ => return None,
            }
            let id = SketchEntityId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity"),
                cadmpeg_ir::ids::IdentityKey::from(*profile).dash(member),
            );
            profile_of.insert(id.clone(), index);
            curves.push(SketchEntity::<Planar> {
                construction: Some(false),
                ..SketchEntity::<Planar>::new(id, sketch.clone(), EntityDefinition::Free(curve))
            });
        }
    }
    let arranged = |index: Option<usize>| {
        curves
            .iter()
            .filter(|entity| index.is_none_or(|index| profile_of.get(&entity.id) == Some(&index)))
            .cloned()
            .collect::<Vec<_>>()
    };
    for index in 0..profiles.len() {
        let own = arranged(Some(index));
        let arrangement = Arrangement::new(&own, &sketch).ok()?;
        if arrangement.whole_loops()?.len() != 1 || arrangement.faces().ok()?.pinched_outside() {
            return None;
        }
    }
    let all = arranged(None);
    let arrangement = Arrangement::new(&all, &sketch).ok()?;
    let faces = arrangement.faces().ok()?;
    if faces.pinched_outside() {
        return None;
    }
    if let Some(loops) = arrangement.whole_loops() {
        let mut owners = BTreeSet::new();
        for entry in &loops {
            let own = entry
                .uses
                .iter()
                .map(|part| profile_of.get(&part.entity).copied())
                .collect::<Option<BTreeSet<_>>>()?;
            if own.len() != 1 || !owners.insert(own) {
                return None;
            }
            let levels =
                std::iter::successors(Some(entry), |entry| entry.parent.map(|at| &loops[at]))
                    .count();
            if levels > 3 {
                return None;
            }
        }
        return Some(owners.len() == profiles.len());
    }
    Some(
        profiles.len() == 2
            && faces.faces().len() == 3
            && faces.faces().iter().all(|face| {
                !face.pinched
                    && face.open.is_empty()
                    && face.holes.is_empty()
                    && face.outer.iter().all(|part| !part.doubled)
            }),
    )
}

#[cfg(test)]
mod tests;
