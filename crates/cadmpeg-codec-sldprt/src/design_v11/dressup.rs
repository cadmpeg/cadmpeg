// SPDX-License-Identifier: Apache-2.0
//! Typed edge treatments from decoded feature operands.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet, FilletSize,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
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
    swept::walk(features, OperationFamily::Chamfer, |feature, _| {
        if let Some((chamfer, parameter)) = chamfer(feature, context) {
            feature.definition.operation = FeatureOperation::Chamfer(Box::new(chamfer));
            if let Some(parameter) = parameter {
                bound.insert(parameter, Quantity::LENGTH);
            }
        }
    });
    bound
}

fn edges<O: MemberOrder>(value: &EdgeSelection) -> Option<Selection<O>> {
    let native = match value {
        EdgeSelection::Unresolved => None,
        EdgeSelection::Native(value) => Some(vec![value.clone()].try_into().ok()?),
        _ => return None,
    };
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native,
    })
}

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

fn chamfer(feature: &Feature, context: &Context<'_>) -> Option<(Chamfer, Option<ParameterId>)> {
    let source = context
        .model
        .features
        .iter()
        .find(|source| source.id == feature.id)?;
    let FeatureDefinition::Operation(OldOperation::Chamfer {
        groups,
        flip_direction,
    }) = source.evaluation.definition()
    else {
        return None;
    };
    let [group] = groups.as_slice() else {
        return None;
    };
    let ChamferSpec::Distance { distance } = group.spec else {
        return None;
    };
    let edges = edges(&group.edges)?;
    let record = feature.native_ref.as_deref().and_then(|native| {
        context
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.id == native)
    });
    if record.is_some_and(|record| record.parameters.len() > 1) {
        return None;
    }
    let parameter = record.and_then(|record| {
        let mut values = record.parameters.iter();
        let (name, value) = values.next().filter(|_| values.next().is_none())?;
        let parsed = crate::history::literals::parse_positive_length_mm(value)
            .or_else(|| crate::history::literals::parse_positive_dimension_length_mm(value))?;
        (parsed == distance)
            .then(|| context.entries.owned(&feature.id, name.as_str()))
            .flatten()
            .cloned()
    });
    let size = parameter
        .clone()
        .map_or(Dimension::Literal(distance), Dimension::Parameter);
    Some((
        Chamfer {
            sets: vec![ChamferSet {
                edges,
                size: Some(ChamferSize::Distance(size)),
                reference: None,
                flip: Some(Dimension::Literal(*flip_direction)),
                measure: None,
            }],
            controls: controls(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        parameter,
    ))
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
    let edges = edges(&group.edges)?;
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
            controls: controls(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        parameter,
    ))
}
