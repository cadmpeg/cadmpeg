// SPDX-License-Identifier: Apache-2.0
//! What a configuration's own lane states of the definitions (§5.11).
//!
//! The readers read the operations once more from the lane of each
//! configuration, the active one's included. The geometry of a datum is the
//! value of its construction in that configuration. An extrude or a revolve
//! whose lane chooses another end or operation than the active
//! configuration's has a definition of its own there. Any other feature whose
//! lane states it otherwise is named in a loss, and so is one that is stated
//! otherwise than by the active configuration's lane.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::features::{ConfigurationId, FeatureId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::{SketchId, SpatialSketchId};

use super::super::read::objects::Objects;
use super::alternatives::{self, Held};
use super::Configurations;
use crate::design_read::nodes::Node;
use crate::design_read::DesignRead;
use crate::loss::{NamedCount, SldprtLossCode};

/// States in the datums of `features` what `stated`, the features as each
/// configuration's lane states them, hold, and in `configurations` the
/// definitions that they hold of features. Returns the note of the features
/// whose own definition is not stated. `current` holds the features as the
/// active lane states them and the solid settles them.
pub(in crate::design_v11) fn project(
    configurations: &mut Configurations,
    features: &mut [Feature],
    stated: &[(ConfigurationId, Vec<Feature>)],
    current: &[Feature],
    objects: &Objects<'_>,
    read: &DesignRead,
) -> Option<LossNote> {
    let of = |id: &ConfigurationId| stated.iter().find(|(stated, _)| stated == id);
    let active = configurations.active.as_ref();
    let base = active.and_then(of).map(|(_, features)| features);
    let nodes = active.and_then(|id| read.configuration_nodes.get(id));
    let bound = nodes
        .unwrap_or(&read.nodes)
        .iter()
        .map(|node| (&node.id, sketches(node)))
        .collect::<HashMap<_, _>>();
    let mut unstated = NamedCount::default();
    for (own, feature) in current.iter().zip(&*features) {
        if let (Some(active), false) = (active, same(own, feature)) {
            unstated.push(&format!("{} in {}", own.id.as_str(), active.as_str()));
        }
    }
    for record in &mut configurations.records {
        if active == Some(&record.id) {
            continue;
        }
        let mut named = HashSet::new();
        let mut differs = |feature: &FeatureId| {
            if named.insert(feature.clone()) {
                unstated.push(&format!("{} in {}", feature.as_str(), record.id.as_str()));
            }
        };
        let own = of(&record.id).map_or(&[][..], |(_, features)| features);
        for (at, own) in own.iter().enumerate() {
            let feature = &mut features[at];
            if resolve_in(&record.id, feature, own) {
                continue;
            }
            let base = base.map_or(&*feature, |base| &base[at]);
            if same(own, base) {
                continue;
            }
            let held = Held::of(objects, feature);
            let (base, own) = (&base.definition, &own.definition);
            if !alternatives::same(&alternatives::restate(base, own, held), own) {
                differs(&feature.id);
            }
            let definition = alternatives::restate(&feature.definition, own, held);
            if definition != feature.definition {
                let state = FeatureStateOverride {
                    suppressed: None,
                    definition: Some(definition),
                };
                let features = &mut record.overrides.features;
                features.insert(feature.id.clone(), state);
            }
        }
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
            "{} features do not state all that the lane of a configuration states of them: an \
             extrude or a revolve states its own kind of end and operation alone in a \
             configuration that is not active, and no reading separates a structural difference \
             of another feature from a dimension's or a selection's: {unstated}",
            unstated.count()
        ))
    })
}

/// The planar and the spatial sketch that `node` owns.
fn sketches(node: &Node) -> (Option<(&SketchId, bool)>, Option<&SpatialSketchId>) {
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
/// `configuration`; `false` where the two follow other references, or none:
/// the value of a fixed element is its definition (§5.9).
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
    if base.inputs.is_empty() && base.after.is_empty() {
        return false;
    }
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
