// SPDX-License-Identifier: Apache-2.0
//! The definitions that a configuration's own lane states (§5.11).
//!
//! The readers read the operations once more from the lane of each
//! configuration, the active one's included. An operation that the lane of
//! another configuration states otherwise than the active one's is an
//! override of that configuration, where the base states what the active
//! one's lane states. The geometry of a datum is the value of its
//! construction in that configuration.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::features::ConfigurationId;
use cadmpeg_ir::report::loss::LossNote;

use super::Configurations;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::DesignRead;
use crate::loss::{NamedCount, SldprtLossCode};

/// States in `configurations` and in the datums of `features` what `stated`,
/// the features as each configuration's lane states them, hold, and returns
/// the note of the features whose own definition is not stated.
pub(in crate::design_v11) fn project(
    configurations: &mut Configurations,
    features: &mut [Feature],
    stated: &[(ConfigurationId, Vec<Feature>)],
    read: &DesignRead,
) -> Option<LossNote> {
    let of = |id: &ConfigurationId| stated.iter().find(|(stated, _)| stated == id);
    let active = configurations.active.as_ref().and_then(of);
    let mut unstated = NamedCount::default();
    for record in &mut configurations.records {
        if configurations.active.as_ref() == Some(&record.id) {
            continue;
        }
        let mut differs = |feature: &Feature| {
            unstated.push(&format!(
                "{} in {}",
                feature.id.as_str(),
                record.id.as_str()
            ));
        };
        let own = of(&record.id).map_or(&[][..], |(_, features)| features);
        for (at, own) in own.iter().enumerate() {
            let feature = &mut features[at];
            if resolve_in(&record.id, feature, own) || same(own, feature) {
                continue;
            }
            let active = active.map(|(_, features)| &features[at]);
            if active.is_some_and(|active| active.definition == own.definition) {
                continue;
            }
            let replaces = active.is_some_and(|active| same(active, feature));
            if !replaces || !reads(own) || !reads(feature) {
                differs(feature);
                continue;
            }
            record.overrides.features.insert(
                feature.id.clone(),
                FeatureStateOverride {
                    suppressed: None,
                    definition: Some(own.definition.clone()),
                },
            );
        }
        let sketches = |nodes: &[Node]| {
            let bound = nodes.iter().filter_map(|node| match &node.role {
                Role::Sketch(sketch) => Some((node.id.clone(), sketch.clone()?)),
                _ => None,
            });
            bound.collect::<HashMap<_, _>>()
        };
        let base = sketches(&read.nodes);
        let own = read.configuration_nodes.get(&record.id);
        let own = sketches(own.map_or(&[][..], Vec::as_slice));
        for feature in features.iter() {
            let pair = own.get(&feature.id).zip(base.get(&feature.id));
            if pair.is_some_and(|(own, base)| own != base) {
                differs(feature);
            }
        }
    }
    (!unstated.is_empty()).then(|| {
        SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
            "{} features of a configuration that is not active state no definition of their own \
             where its lane states another than the active configuration's: {unstated}",
            unstated.count()
        ))
    })
}

/// Whether the decoder reads every operand of `feature`.
fn reads(feature: &Feature) -> bool {
    feature.unstated.is_none()
        && !matches!(
            feature.definition.operation,
            FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }
        )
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
