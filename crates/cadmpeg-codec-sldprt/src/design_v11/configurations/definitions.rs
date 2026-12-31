// SPDX-License-Identifier: Apache-2.0
//! What a configuration's own lane states of the definitions (§5.11).
//!
//! The readers read the operations once more from the lane of each
//! configuration, the active one's included. The geometry of a datum is the
//! value of its construction in that configuration. An extrude or a revolve
//! whose lane chooses another end, operation, or identified profile than the
//! active configuration's has a definition of its own there. A combine or a
//! sweep whose object both lanes hold states its own selected inputs. Any
//! other feature whose lane states it otherwise is named in a loss, and so is
//! one that is stated otherwise than by the active configuration's lane, or
//! whose lane holds an alternative that is not read.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::configuration::{
    DesignConfiguration, FeatureStateOverride, ParameterLookup, Stated as ConfiguredStatements,
};
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::ids::{ParameterId, ParameterProgramId};
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::program::ParameterProgram;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveAngle;

use super::super::ops::revolve::full_turn;
use super::super::read::objects::Objects;
use super::alternatives::{self, Held};
use super::Configurations;
use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;

pub(in crate::design_v11) struct Stated {
    pub(in crate::design_v11) configuration: ConfigurationId,
    pub(in crate::design_v11) features: Vec<Feature>,
    pub(in crate::design_v11) held: HashSet<String>,
    pub(in crate::design_v11) unread: HashSet<String>,
}

impl Stated {
    fn holds_unread(&self, feature: &Feature) -> bool {
        let record = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str);
        record.is_some_and(|record| self.unread.contains(record))
    }
}

pub(in crate::design_v11) fn project(
    configurations: &mut Configurations,
    features: &mut [Feature],
    stated: &[Stated],
    current: &[Feature],
    objects: &Objects<'_>,
    read: &DesignRead,
    parameters: &[DesignParameter],
) -> Option<LossNote> {
    let of = |id: &ConfigurationId| stated.iter().find(|stated| stated.configuration == *id);
    let active = configurations.active.as_ref();
    let base_lane = active.and_then(of);
    let base = base_lane;
    let nodes = active.and_then(|id| read.configuration_nodes.get(id));
    let bound = nodes
        .unwrap_or(&read.nodes)
        .iter()
        .map(|node| (&node.id, sketches(node)))
        .collect::<HashMap<_, _>>();
    let parents: HashMap<ConfigurationId, Option<ConfigurationId>> = configurations
        .records
        .iter()
        .map(|record| (record.id.clone(), record.parent.clone()))
        .collect();
    // The parameter values that a record inherits, as its parents state them
    // before the features below are written to the records.
    let levels = configurations.records.clone();
    let mut table_targets = HashMap::<(ConfigurationId, FeatureId), FeatureDefinition>::new();
    if let Some(active_id) = active {
        for (own, feature) in current.iter().zip(&*features) {
            if alternatives::can_restate_table_pattern(&feature.definition, &own.definition) {
                let definition = alternatives::restate(
                    &feature.definition,
                    &own.definition,
                    Held::of(objects, feature),
                );
                table_targets.insert((active_id.clone(), feature.id.clone()), definition);
            }
        }
    }
    for record in &configurations.records {
        if active == Some(&record.id) {
            continue;
        }
        let Some(lane) = of(&record.id) else {
            continue;
        };
        for (own, feature) in lane.features.iter().zip(&*features) {
            if alternatives::can_restate_table_pattern(&feature.definition, &own.definition) {
                let definition = alternatives::restate(
                    &feature.definition,
                    &own.definition,
                    Held::of(objects, feature),
                );
                table_targets.insert((record.id.clone(), feature.id.clone()), definition);
            }
        }
    }
    let mut unstated = NamedCount::default();
    if let Some(active_id) = active {
        let mut active_overrides = Vec::new();
        for (own, feature) in current.iter().zip(&*features) {
            let unread = base.is_some_and(|base| base.holds_unread(feature));
            if let Some(definition) = table_targets.get(&(active_id.clone(), feature.id.clone())) {
                let inherited = inherited_table_definition(
                    active_id,
                    &feature.id,
                    &parents,
                    &table_targets,
                    &feature.definition,
                );
                let covered = alternatives::same(definition, &own.definition, || false);
                if definition != inherited {
                    active_overrides.push((feature.id.clone(), definition.clone()));
                }
                if unread || !covered {
                    unstated.push(format!("{} in {}", own.id.as_str(), active_id.as_str()));
                }
            } else if unread || !same(own, feature) {
                unstated.push(format!("{} in {}", own.id.as_str(), active_id.as_str()));
            }
        }
        if !active_overrides.is_empty() {
            if let Some(record) = configurations
                .records
                .iter_mut()
                .find(|record| record.id == *active_id)
            {
                for (feature_id, definition) in active_overrides {
                    record.overrides.features.insert(
                        feature_id,
                        FeatureStateOverride {
                            definition: Some(definition),
                            ..FeatureStateOverride::new()
                        },
                    );
                }
            }
        }
    }
    for record in &mut configurations.records {
        if active == Some(&record.id) {
            continue;
        }
        let mut named = HashSet::new();
        let mut differs = |feature: &FeatureId| {
            if named.insert(feature.clone()) {
                unstated.push(format!("{} in {}", feature.as_str(), record.id.as_str()));
            }
        };
        let lane = of(&record.id);
        for (at, own) in lane
            .map_or(&[][..], |lane| &lane.features)
            .iter()
            .enumerate()
        {
            let feature = &mut features[at];
            if lane.is_some_and(|lane| lane.holds_unread(feature)) {
                differs(&feature.id);
            }
            if resolve_in(&record.id, feature, own) {
                continue;
            }
            let base = base.map_or(&*feature, |base| &base.features[at]);
            let table_pattern =
                alternatives::can_restate_table_pattern(&feature.definition, &own.definition);
            if !table_pattern && same(own, base) {
                continue;
            }
            let held = Held::of(objects, feature);
            let (base, own) = (&base.definition, &own.definition);
            let inputs_held = feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .is_some_and(|record| {
                    lane.is_some_and(|lane| lane.held.contains(record))
                        && base_lane.is_some_and(|lane| lane.held.contains(record))
                });
            let mut restated = alternatives::restate(base, own, held);
            if inputs_held {
                restate_selected_inputs(&mut restated, own);
            }
            let active_nodes = nodes.unwrap_or(&read.nodes);
            let record_ref = feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str);
            if let Some(own_nodes) = read.configuration_nodes.get(&record.id) {
                restate_profile(&mut restated, own, record_ref, active_nodes, own_nodes);
            }
            let level_of = |id: &ConfigurationId| levels.iter().find(|level| &level.id == id);
            let chain = level_of(&record.id).map(|first| first.chain(level_of).levels);
            let partial = || partial(own, chain.as_deref().unwrap_or_default(), parameters);
            if !alternatives::same(&restated, own, partial) {
                differs(&feature.id);
            }
            let mut definition = alternatives::restate(&feature.definition, own, held);
            if inputs_held {
                restate_selected_inputs(&mut definition, own);
            }
            if let Some(own_nodes) = read.configuration_nodes.get(&record.id) {
                restate_profile(&mut definition, own, record_ref, active_nodes, own_nodes);
            }
            let inherited = if table_pattern {
                inherited_table_definition(
                    &record.id,
                    &feature.id,
                    &parents,
                    &table_targets,
                    &feature.definition,
                )
            } else {
                &feature.definition
            };
            if definition != *inherited {
                let state = FeatureStateOverride {
                    definition: Some(definition),
                    ..FeatureStateOverride::new()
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
             extrude or a revolve states its own kind of end, operation, and identified profile, \
             a combine states its selections and operation, and a sweep states its section \
             and path; no reading separates a structural difference of another feature from a \
             selection's: {unstated}",
            unstated.count()
        ))
    })
}

fn inherited_table_definition<'a>(
    configuration: &ConfigurationId,
    feature: &FeatureId,
    parents: &HashMap<ConfigurationId, Option<ConfigurationId>>,
    target_defs: &'a HashMap<(ConfigurationId, FeatureId), FeatureDefinition>,
    base_definition: &'a FeatureDefinition,
) -> &'a FeatureDefinition {
    let mut cursor = parents.get(configuration).and_then(Option::as_ref);
    let mut steps = 0_usize;
    while let Some(parent) = cursor {
        if steps >= parents.len() {
            break;
        }
        let Some(next) = steps.checked_add(1_usize) else {
            break;
        };
        steps = next;
        if let Some(definition) = target_defs.get(&(parent.clone(), feature.clone())) {
            return definition;
        }
        cursor = parents.get(parent).and_then(Option::as_ref);
    }
    base_definition
}

fn restate_selected_inputs(definition: &mut FeatureDefinition, own: &FeatureDefinition) {
    match (&mut definition.operation, &own.operation) {
        (FeatureOperation::Combine(base), FeatureOperation::Combine(own)) => {
            base.target.clone_from(&own.target);
            base.tools.clone_from(&own.tools);
            base.op.clone_from(&own.op);
        }
        (FeatureOperation::Sweep(base), FeatureOperation::Sweep(own)) => {
            base.section.clone_from(&own.section);
            base.path.clone_from(&own.path);
        }
        _ => {}
    }
}

fn restate_profile(
    definition: &mut FeatureDefinition,
    own: &FeatureDefinition,
    record: Option<&str>,
    active_nodes: &[Node],
    own_nodes: &[Node],
) {
    use cadmpeg_ir::design::selection::Picks;
    let profile = |nodes: &[Node]| {
        let node = nodes
            .iter()
            .find(|node| Some(node.native_ref.as_str()) == record)?;
        match &node.role {
            Role::Extrude(profile) | Role::Revolve(profile)
                if !matches!(profile, Profile::Unread) =>
            {
                Some(profile.clone())
            }
            _ => None,
        }
    };
    let (Some(active), Some(alternate)) = (profile(active_nodes), profile(own_nodes)) else {
        return;
    };
    if active == alternate {
        return;
    }
    let (base, own) = match (&mut definition.operation, &own.operation) {
        (FeatureOperation::Extrude(base), FeatureOperation::Extrude(own)) => {
            (&mut base.profile, &own.profile)
        }
        (FeatureOperation::Revolve(base), FeatureOperation::Revolve(own)) => {
            (&mut base.profile, &own.profile)
        }
        _ => return,
    };
    if matches!(own.picks, Picks::Named(_)) {
        base.clone_from(own);
    }
}

fn partial(
    own: &FeatureDefinition,
    chain: &[&DesignConfiguration],
    parameters: &[DesignParameter],
) -> bool {
    let FeatureOperation::Revolve(revolve) = &own.operation else {
        return false;
    };
    let Some(Span::Between { end, .. }) = &revolve.span else {
        return true;
    };
    let angle = match &**end {
        Limit::Amount(Dimension::Literal(angle)) => Some(angle.get()),
        Limit::Amount(Dimension::Parameter(id)) => match value_in(chain, parameters, id) {
            Some(ParameterValue::Number(angle)) => Some(angle.get()),
            _ => None,
        },
        _ => None,
    };
    !full_turn(angle.and_then(PositiveAngle::new))
}

/// The parameters as a list: a decoded document has no parameter programs.
struct Listed<'a>(&'a [DesignParameter]);

impl<'a> ParameterLookup<'a> for Listed<'a> {
    fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        self.0.iter().find(|parameter| &parameter.id == id)
    }

    fn program(&self, _: &ParameterProgramId) -> Option<&'a ParameterProgram> {
        None
    }
}

/// The value of the parameter in the configuration whose chain, nearest
/// first, is `chain`.
fn value_in<'a>(
    chain: &[&'a DesignConfiguration],
    parameters: &'a [DesignParameter],
    id: &ParameterId,
) -> Option<&'a ParameterValue> {
    let listed = Listed(parameters);
    let record = listed.parameter(id)?;
    let levels = chain.iter().map(|level| &level.overrides.parameters);
    listed.cache_over(record, levels, ConfiguredStatements::of(chain))
}

fn sketches(node: &Node) -> (Option<(&SketchId, bool)>, Option<&SpatialSketchId>) {
    (node.owned_sketch(), node.spatial_sketch())
}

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

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::configuration::{Overrides, ParameterOverride};
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::scalar::FiniteReal;

    use super::*;

    #[test]
    fn a_value_that_only_the_parent_overrides_holds_in_the_child() {
        let number = |value| Some(ParameterValue::Number(FiniteReal::new(value).unwrap()));
        let scope = ProductDefinitionId::mint("sldprt:model:product-definition#root").unwrap();
        let id = ParameterId::mint("sldprt:model:parameter#angle").unwrap();
        let parameters = [DesignParameter {
            kind: Some(ValueKind::Quantity(Quantity::ANGLE)),
            value: number(1.0),
            ..DesignParameter::new(id.clone(), scope.clone(), ParameterDefinition::Unset)
        }];
        let configuration = |name: &str, overrides| {
            DesignConfiguration::new(
                ConfigurationId::mint(format!("sldprt:model:configuration#{name}")).unwrap(),
                scope.clone(),
                overrides,
            )
        };
        let value = ParameterOverride {
            value: number(2.0),
            ..ParameterOverride::new()
        };
        let parent = configuration(
            "parent",
            Overrides {
                parameters: [(id.clone(), value)].into(),
                ..Overrides::default()
            },
        );
        let child = DesignConfiguration {
            parent: Some(parent.id.clone()),
            ..configuration("child", Overrides::default())
        };
        assert_eq!(
            value_in(&[&child, &parent], &parameters, &id),
            number(2.0).as_ref()
        );
    }
}
