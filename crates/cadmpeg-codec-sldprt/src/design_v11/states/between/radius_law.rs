// SPDX-License-Identifier: Apache-2.0
//! The radius law of a variable fillet along one straight edge between two
//! planes, from the rails of the blend that the fillet made.

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{Along, FilletSet, FilletSize, StationAt, Stations};
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::selection::{OrderedSelection, Picks};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::blend_rails::{BlendRails, StraightEdge};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// State that the radius of each set of `features` is linear where the blend
/// that the feature made in `geometry` proves it. `makers` holds the position
/// of the feature that made each face. The result names each stated field.
pub(super) fn apply(
    features: &mut [Feature],
    makers: &HashMap<&FaceId, usize>,
    geometry: &Topology,
) -> Result<Vec<(FeatureId, FieldName)>, ResourceLimit> {
    let mut stated = Vec::new();
    let mut rails = None;
    for (at, feature) in features.iter_mut().enumerate() {
        let FeatureOperation::Fillet(fillet) = &mut feature.definition.operation else {
            continue;
        };
        for (index, set) in fillet.sets.iter_mut().enumerate() {
            let FilletSet::Edges { edges, section, .. } = set else {
                continue;
            };
            let Some(FilletSize::Variable(stations)) = &mut section.size else {
                continue;
            };
            let Some(edge) = straight_edge(edges).filter(|_| unstated(stations)) else {
                continue;
            };
            let rails = rails.get_or_insert_with(|| BlendRails::new(geometry));
            let blends = geometry
                .faces
                .iter()
                .map(|face| &face.id)
                .filter(|face| makers.get(face) == Some(&at));
            if !rails.prove_linear_radius(blends, edge, LINEAR_RESOLUTION_MM)? {
                continue;
            }
            let path = format!("definition.operation.value.sets.{index}.section.size.value.law");
            if let Ok(field) = FieldName::try_from(path) {
                stations.law = Some(Interpolation::Linear);
                stated.push((feature.id.clone(), field));
            }
        }
    }
    Ok(stated)
}

/// Whether `stations` state no law and one radius at each end of the chain.
fn unstated<Q>(stations: &Stations<Q>) -> bool {
    let ends = |at: &StationAt| {
        let StationAt::Parameter {
            along: Along::Chain {},
            fraction: Some(Dimension::Literal(fraction)),
        } = at
        else {
            return None;
        };
        Some(fraction.get())
    };
    let [first, last] = stations.points.as_slice() else {
        return false;
    };
    stations.law.is_none() && ends(&first.at) == Some(0.0) && ends(&last.at) == Some(1.0)
}

/// The one edge of `edges`, where it is straight.
fn straight_edge(edges: &OrderedSelection) -> Option<StraightEdge> {
    let Picks::Named(members) = &edges.picks else {
        return None;
    };
    let [pick] = members.as_slice() else {
        return None;
    };
    let witness = pick.witness.as_ref()?;
    let ([InlineCurve::Line(_)], Some([start, end])) =
        (witness.curves.as_slice(), witness.endpoints)
    else {
        return None;
    };
    StraightEdge::new(start.get(), end.get())
}
