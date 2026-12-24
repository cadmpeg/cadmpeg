// SPDX-License-Identifier: Apache-2.0
//! The radius law of a variable fillet along one edge or one chain of edges,
//! from the rails of the blend that the fillet made.

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{
    Along, FilletSet, FilletSize, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{OrderedSelection, Picks};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::blend_rails::{BlendEdge, BlendRails};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::design_v11::edge_flange::length_of;

/// State the law of the radius of each set of `features` where the blend that
/// the feature made in `geometry` proves it and has the radii that the set
/// binds to `parameters`. `makers` holds the position of the feature that made
/// each face. The result names each stated field.
pub(super) fn apply(
    features: &mut [Feature],
    parameters: &[DesignParameter],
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
            let Some(chain) = chain(edges).filter(|_| unstated(stations)) else {
                continue;
            };
            let rails = rails.get_or_insert_with(|| BlendRails::new(geometry));
            let blends = geometry
                .faces
                .iter()
                .map(|face| &face.id)
                .filter(|face| makers.get(face) == Some(&at))
                .collect::<Vec<_>>();
            let Ok(proven) = rails.prove_chain(&blends, &chain, LINEAR_RESOLUTION_MM)? else {
                continue;
            };
            if !has_radii(stations, proven.ends, parameters) {
                continue;
            }
            let path = format!("definition.operation.value.sets.{index}.section.size.value.law");
            if let Ok(field) = FieldName::try_from(path) {
                stations.law = Some(proven.law);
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

/// Whether the radii `shown` at the two ends of a blend are the two radii of
/// `stations`, in either order, because the first edge can be stored against
/// the direction of the chain. A radius that is not known on one of the two
/// sides contradicts nothing.
fn has_radii(
    stations: &Stations<NonNegativeLength>,
    shown: Option<[f64; 2]>,
    parameters: &[DesignParameter],
) -> bool {
    let stored = |station: &ValueStation<NonNegativeLength>| match station.value.as_ref()? {
        Dimension::Literal(radius) => Some(radius.get()),
        Dimension::Parameter(parameter) => length_of(parameters, parameter),
        Dimension::Negated(_) => None,
    };
    let [first, last] = stations.points.as_slice() else {
        return false;
    };
    let (Some(first), Some(last), Some([start, end])) = (stored(first), stored(last), shown) else {
        return true;
    };
    let same = |one: f64, other: f64| (one - other).abs() <= LINEAR_RESOLUTION_MM;
    (same(first, start) && same(last, end)) || (same(first, end) && same(last, start))
}

/// The edges of `edges` in their order, where each is a line or an arc between
/// two points.
fn chain(edges: &OrderedSelection) -> Option<Vec<BlendEdge>> {
    let Picks::Named(members) = &edges.picks else {
        return None;
    };
    let edges = members.as_slice().iter().map(|pick| {
        let witness = pick.witness.as_ref()?;
        let ([curve], Some(ends)) = (witness.curves.as_slice(), witness.endpoints) else {
            return None;
        };
        let [start, end] = ends.map(FinitePoint3::get);
        match curve {
            InlineCurve::Line(_) => BlendEdge::line(start, end),
            InlineCurve::Circle(circle) => {
                BlendEdge::arc(circle, start, end, LINEAR_RESOLUTION_MM).ok()
            }
            _ => None,
        }
    });
    edges.collect()
}
