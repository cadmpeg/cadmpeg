// SPDX-License-Identifier: Apache-2.0
//! Typed edge treatments from decoded feature operands.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Fillet, FilletSection, FilletSet, FilletSize,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::edge_treatments::RadiusSpec;
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation, ParameterId};

use super::swept::{self, Context};

pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
) -> HashMap<ParameterId, Quantity> {
    let mut bound = HashMap::new();
    swept::walk(features, OperationFamily::Fillet, |feature, _| {
        if let Some((fillet, parameter)) = fillet(feature, context) {
            feature.definition.operation = FeatureOperation::Fillet(Box::new(fillet));
            if let Some(parameter) = parameter {
                bound.insert(parameter, Quantity::LENGTH);
            }
        }
    });
    bound
}

fn fillet(feature: &Feature, context: &Context<'_>) -> Option<(Fillet, Option<ParameterId>)> {
    let source = context
        .model
        .features
        .iter()
        .find(|source| source.id == feature.id)?;
    let FeatureDefinition::Operation(OldOperation::Fillet { groups }) =
        source.evaluation.definition()
    else {
        return None;
    };
    let [group] = groups.as_slice() else {
        return None;
    };
    if group.tangency_weight.is_some() {
        return None;
    }
    let RadiusSpec::Constant { radius } = group.radius else {
        return None;
    };
    let native = match &group.edges {
        EdgeSelection::Unresolved => None,
        EdgeSelection::Native(value) => Some(vec![value.clone()].try_into().ok()?),
        _ => return None,
    };
    let edges: OrderedSelection = Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native,
    };
    let record = feature.native_ref.as_deref().and_then(|native| {
        context
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.id == native)
    });
    let parameter = record.and_then(|record| {
        let (name, parsed) = ["Radius", "D1"].iter().find_map(|name| {
            if *name == "D1" && crate::history::project::modify::variable_fillet(record) {
                return None;
            }
            record.parameters.get(*name).and_then(|value| {
                let parsed = if *name == "Radius" {
                    crate::history::literals::parse_positive_length_mm(value)
                } else {
                    crate::history::literals::parse_positive_dimension_length_mm(value)
                }?;
                Some((*name, parsed))
            })
        })?;
        (parsed == radius)
            .then(|| context.entries.owned(&feature.id, name))
            .flatten()
            .cloned()
    });
    let size = parameter
        .clone()
        .map_or(Dimension::Literal(radius), Dimension::Parameter);
    Some((
        Fillet {
            sets: vec![FilletSet::Edges {
                edges,
                section: FilletSection {
                    size: Some(FilletSize::Radius(size)),
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: BlendControls {
                corner_style: None,
                corners: Vec::new(),
                limits: Vec::new(),
                keep: None,
                transitions: Vec::new(),
                overflow: None,
                keep_features: None,
                round_corners: None,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        parameter,
    ))
}
