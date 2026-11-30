// SPDX-License-Identifier: Apache-2.0
//! What a configuration's own lane states of the definitions (§5.11).
//!
//! The readers read the operations once more from the lane of each
//! configuration, the active one's included. The geometry of a datum is the
//! value of its construction in that configuration. A feature whose lane
//! states it otherwise than the active configuration's is named in a loss, and
//! so is one that is stated otherwise than by the active configuration's lane.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::features::{ConfigurationId, FeatureId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::{SketchId, SpatialSketchId};

use super::Configurations;
use crate::design_read::nodes::Node;
use crate::design_read::DesignRead;
use crate::loss::{NamedCount, SldprtLossCode};

/// States in the datums of `features` what `stated`, the features as each
/// configuration's lane states them, hold, and returns the note of the
/// features whose own definition is not stated. `current` holds the features
/// as the active lane states them and the solid settles them.
pub(in crate::design_v11) fn project(
    configurations: &Configurations,
    features: &mut [Feature],
    stated: &[(ConfigurationId, Vec<Feature>)],
    current: &[Feature],
    read: &DesignRead,
) -> Option<LossNote> {
    let of = |id: &ConfigurationId| stated.iter().find(|(stated, _)| stated == id);
    let active = configurations.active.as_ref();
    let base = active.and_then(of).map(|(_, features)| features);
    let nodes = active.and_then(|id| read.configuration_nodes.get(id));
    let stated_nodes = bound(&read.nodes);
    let active_nodes = bound(nodes.unwrap_or(&read.nodes));
    let mut unstated = NamedCount::default();
    for record in &configurations.records {
        let mut named = HashSet::new();
        let mut differs = |feature: &FeatureId| {
            if named.insert(feature.clone()) {
                unstated.push(&format!("{} in {}", feature.as_str(), record.id.as_str()));
            }
        };
        let is_active = active == Some(&record.id);
        let own = if is_active {
            current
        } else {
            of(&record.id).map_or(&[][..], |(_, features)| features)
        };
        for (at, own) in own.iter().enumerate() {
            let feature = &mut features[at];
            let states = if is_active {
                same(own, feature)
            } else {
                resolve_in(&record.id, feature, own)
                    || same(own, base.map_or(&*feature, |base| &base[at]))
            };
            if !states {
                differs(&own.id);
            }
        }
        let bound = if is_active {
            &stated_nodes
        } else {
            &active_nodes
        };
        let own = read.configuration_nodes.get(&record.id);
        for node in own.map_or(&[][..], Vec::as_slice) {
            let base = bound.get(&node.id).copied().unwrap_or_default();
            if sketches(node) != base {
                differs(&node.id);
            }
        }
    }
    (!unstated.is_empty()).then(|| {
        SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
            "{} features are not stated as the lane of a configuration states them. The active \
             configuration has what all lanes state, and another configuration has the active \
             one's definition, since no reading separates a structural difference from a \
             dimension's or a selection's: {unstated}",
            unstated.count()
        ))
    })
}

type Sketches<'a> = (Option<(&'a SketchId, bool)>, Option<&'a SpatialSketchId>);

/// The sketches that each of `nodes` owns.
fn bound(nodes: &[Node]) -> HashMap<&FeatureId, Sketches<'_>> {
    nodes
        .iter()
        .map(|node| (&node.id, sketches(node)))
        .collect()
}

/// The planar and the spatial sketch that `node` owns.
fn sketches(node: &Node) -> Sketches<'_> {
    (node.owned_sketch(), node.spatial_sketch())
}

/// Whether `a` and `b` state one definition, whatever values their
/// constructions have in configurations.
fn same(a: &Feature, b: &Feature) -> bool {
    let plain = |feature: &Feature| {
        let mut definition = feature.definition.clone();
        if let FeatureOperation::Datum(datum) = &mut definition.operation {
            match &mut datum.element {
                DatumElement::Plane(plane) => plane.resolved_in.clear(),
                DatumElement::Axis(axis) => axis.resolved_in.clear(),
                DatumElement::Points(points) => {
                    for point in points {
                        point.resolved_in.clear();
                    }
                }
                DatumElement::Frame(frame) => frame.resolved_in.clear(),
            }
        }
        definition
    };
    plain(a) == plain(b)
}

/// States in the datum of `base` the geometry that the datum of `own` has in
/// `configuration`; `false` where the two follow other references.
fn resolve_in(configuration: &ConfigurationId, base: &mut Feature, own: &Feature) -> bool {
    let (FeatureOperation::Datum(base), FeatureOperation::Datum(own)) =
        (&mut base.definition.operation, &own.definition.operation)
    else {
        return false;
    };
    match (&mut base.element, &own.element) {
        (DatumElement::Plane(base), DatumElement::Plane(own)) => value(configuration, base, own),
        (DatumElement::Axis(base), DatumElement::Axis(own)) => value(configuration, base, own),
        (DatumElement::Frame(base), DatumElement::Frame(own)) => value(configuration, base, own),
        (DatumElement::Points(base), DatumElement::Points(own)) => {
            let ([base], [own]) = (&mut base[..], &own[..]) else {
                return false;
            };
            value(configuration, base, own)
        }
        _ => false,
    }
}

fn value<K: ConstructionKind>(
    configuration: &ConfigurationId,
    base: &mut Construction<K>,
    own: &Construction<K>,
) -> bool
where
    Construction<K>: Clone + PartialEq,
{
    let Some(resolved) = &own.resolved else {
        return false;
    };
    let mut plain = base.clone();
    plain.resolved = Some(resolved.clone());
    plain.resolved_in = BTreeMap::new();
    if plain != *own {
        return false;
    }
    base.resolved_in
        .insert(configuration.clone(), resolved.clone());
    true
}
