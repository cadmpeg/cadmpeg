// SPDX-License-Identifier: Apache-2.0
//! Typed edge treatments from decoded feature operands.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, PickTarget, Picks, Selection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::features::{
    FeatureDefinition, FeatureId, FeatureOperation as OldOperation, ParameterId,
};
use cadmpeg_ir::scalar::{Angle, Length};

use super::swept::{self, Context};

#[derive(Default)]
pub(super) struct Dressups {
    pub(super) bound: HashMap<ParameterId, Quantity>,
    pub(super) reference_unread: Vec<FeatureId>,
}

pub(super) fn project(features: &mut [Feature], context: &Context<'_>) -> Dressups {
    let order = features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let mut out = Dressups::default();
    swept::walk(features, OperationFamily::Fillet, |feature, _| {
        if let Some((fillet, dimensions)) = fillet(feature, context, &order) {
            feature.definition.operation = FeatureOperation::Fillet(Box::new(fillet));
            out.bound.extend(dimensions);
        }
    });
    swept::walk(features, OperationFamily::Chamfer, |feature, _| {
        if let Some((chamfer, dimensions, reference_unread)) = chamfer(feature, context, &order) {
            feature.definition.operation = FeatureOperation::Chamfer(Box::new(chamfer));
            out.bound.extend(dimensions);
            if reference_unread {
                out.reference_unread.push(feature.id.clone());
            }
        }
    });
    out
}

fn edges<O: MemberOrder>(
    value: &EdgeSelection,
    owner: &FeatureId,
    order: &HashMap<FeatureId, usize>,
) -> Option<Selection<O>> {
    let (picks, native) = match value {
        EdgeSelection::Unresolved => (Picks::Unread, None),
        EdgeSelection::Native(value) => (Picks::Unread, Some(vec![value.clone()].try_into().ok()?)),
        EdgeSelection::Generated { edges, native } => {
            let position = order.get(owner)?;
            let picks = edges
                .iter()
                .map(|edge| {
                    if order.get(&edge.feature)? >= position {
                        return None;
                    }
                    let mut pick = super::sketch::pick(PickTarget::Native {
                        within: Some(NativeOwner::Feature(edge.feature.clone())),
                    });
                    pick.native = Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("sldprt"),
                        value: NativeNameValue::Text(cadmpeg_core::text::NonBlankString::new(
                            edge.local_id.as_str(),
                        )?),
                    });
                    Some(pick)
                })
                .collect::<Option<Vec<_>>>()?;
            (
                Picks::Named(Members::new(picks).ok()?),
                Some(vec![native.as_str().to_owned()].try_into().ok()?),
            )
        }
        _ => return None,
    };
    Some(Selection {
        at: Anchor::Input,
        picks,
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

fn chamfer(
    feature: &Feature,
    context: &Context<'_>,
    order: &HashMap<FeatureId, usize>,
) -> Option<(Chamfer, HashMap<ParameterId, Quantity>, bool)> {
    let source = context
        .model
        .features
        .iter()
        .find(|source| source.id == feature.id)?;
    let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) =
        source.evaluation.definition()
    else {
        return None;
    };
    let [group] = groups.as_slice() else {
        return None;
    };
    let edges = edges(&group.edges, &feature.id, order)?;
    let record = feature.native_ref.as_deref().and_then(|native| {
        context
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.id == native)
    });
    let mut bound = HashMap::new();
    let mut options = BTreeMap::new();
    let parameter = |distance| {
        record.and_then(|record| {
            let mut values = record.parameters.iter();
            let (name, value) = values.next().filter(|_| values.next().is_none())?;
            let parsed = crate::history::literals::parse_positive_length_mm(value)
                .or_else(|| crate::history::literals::parse_positive_dimension_length_mm(value))?;
            (parsed == distance)
                .then(|| context.entries.owned(&feature.id, name.as_str()))
                .flatten()
                .cloned()
        })
    };
    let (size, reference_unread) = match group.spec {
        ChamferSpec::Distance { distance } => {
            if record.is_some_and(|record| record.parameters.len() > 1) {
                return None;
            }
            let parameter = parameter(distance);
            if let Some(id) = &parameter {
                bound.insert(id.clone(), Quantity::LENGTH);
            }
            (
                Some(ChamferSize::Distance(
                    parameter.map_or(Dimension::Literal(distance), Dimension::Parameter),
                )),
                false,
            )
        }
        ChamferSpec::TwoDistances { first, second } => {
            let record = record?;
            let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) =
                crate::history::project::modify::project_chamfer(record)
            else {
                return None;
            };
            if !matches!(groups[0].spec, ChamferSpec::TwoDistances { .. })
                || record.parameters.len() != 2
            {
                return None;
            }
            let names = if record.parameters.contains_key("Distance1")
                && record.parameters.contains_key("Distance2")
            {
                ["Distance1", "Distance2"]
            } else if record.parameters.contains_key("D1") && record.parameters.contains_key("D2") {
                ["D1", "D2"]
            } else {
                return None;
            };
            // The record carries the dimension's display text, which a part
            // may round or state in another unit. A parameter is bound only
            // where that text restates the stored value exactly.
            let restates = |name: &str, value| {
                record
                    .parameters
                    .get(name)
                    .and_then(|text| {
                        crate::history::literals::parse_positive_dimension_length_mm(text)
                    })
                    .is_some_and(|parsed| parsed == value)
            };
            for (name, key, value) in [
                (
                    names[0],
                    cadmpeg_ir::codec_name!("sldprt:chamfer_first"),
                    first,
                ),
                (
                    names[1],
                    cadmpeg_ir::codec_name!("sldprt:chamfer_second"),
                    second,
                ),
            ] {
                let id = restates(name, value)
                    .then(|| context.entries.owned(&feature.id, name))
                    .flatten()
                    .cloned();
                if let Some(id) = &id {
                    bound.insert(id.clone(), Quantity::LENGTH);
                }
                options.insert(
                    key,
                    NativeOption::Length(id.map_or(
                        Dimension::Literal(Length::from(value)),
                        Dimension::Parameter,
                    )),
                );
            }
            (None, true)
        }
        ChamferSpec::DistanceAngle { distance, angle } => {
            let record = record?;
            let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) =
                crate::history::project::modify::project_chamfer(record)
            else {
                return None;
            };
            if !matches!(groups[0].spec, ChamferSpec::DistanceAngle { .. })
                || record.parameters.len() != 2
            {
                return None;
            }
            let names = if record.parameters.contains_key("Distance")
                && record.parameters.contains_key("Angle")
            {
                ["Distance", "Angle"]
            } else if record.parameters.contains_key("D1") && record.parameters.contains_key("D2") {
                ["D1", "D2"]
            } else {
                return None;
            };
            // The record carries the dimension's display text, which a part
            // may round or state in another unit. A parameter is bound only
            // where that text restates the stored value exactly.
            let distance_restated = record
                .parameters
                .get(names[0])
                .and_then(|text| crate::history::literals::parse_positive_dimension_length_mm(text))
                .is_some_and(|parsed| parsed == distance);
            let angle_restated = record
                .parameters
                .get(names[1])
                .and_then(|text| crate::history::literals::parse_bounded_angle_rad(text))
                .is_some_and(|parsed| parsed == angle);
            let distance_id = distance_restated
                .then(|| context.entries.owned(&feature.id, names[0]))
                .flatten()
                .cloned();
            let angle_id = angle_restated
                .then(|| context.entries.owned(&feature.id, names[1]))
                .flatten()
                .cloned();
            if let Some(id) = &distance_id {
                bound.insert(id.clone(), Quantity::LENGTH);
            }
            if let Some(id) = &angle_id {
                bound.insert(id.clone(), Quantity::ANGLE);
            }
            options.insert(
                cadmpeg_ir::codec_name!("sldprt:chamfer_distance"),
                NativeOption::Length(distance_id.map_or(
                    Dimension::Literal(Length::from(distance)),
                    Dimension::Parameter,
                )),
            );
            options.insert(
                cadmpeg_ir::codec_name!("sldprt:chamfer_angle"),
                NativeOption::Angle(angle_id.map_or(
                    Dimension::Literal(Angle::new(angle.get())?),
                    Dimension::Parameter,
                )),
            );
            (None, true)
        }
        ChamferSpec::Unresolved { .. } => return None,
    };
    Some((
        Chamfer {
            sets: vec![ChamferSet {
                edges,
                size,
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: controls(),
            native_options: options,
            source_settings: BTreeMap::new(),
        },
        bound,
        reference_unread,
    ))
}

fn fillet(
    feature: &Feature,
    context: &Context<'_>,
    order: &HashMap<FeatureId, usize>,
) -> Option<(Fillet, HashMap<ParameterId, Quantity>)> {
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
    let edges = edges(&group.edges, &feature.id, order)?;
    let record = feature.native_ref.as_deref().and_then(|native| {
        context
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.id == native)
    });
    let mut bound = HashMap::new();
    let constant_parameter = |radius| {
        record.and_then(|record| {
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
        })
    };
    let size = match &group.radius {
        RadiusSpec::Constant { radius } => {
            let parameter = constant_parameter(*radius);
            if let Some(parameter) = &parameter {
                bound.insert(parameter.clone(), Quantity::LENGTH);
            }
            FilletSize::Radius(parameter.map_or(Dimension::Literal(*radius), Dimension::Parameter))
        }
        RadiusSpec::Variable { points } => {
            let record = record?;
            let FeatureDefinition::Operation(OldOperation::Fillet { groups }) =
                crate::history::project::modify::project_fillet(record)
            else {
                return None;
            };
            let explicit = groups.as_slice().first()?.radius == group.radius;
            if !explicit && (!crate::history::project::modify::variable_fillet(record)
                || record.parameters.len() < 2
                || !record.parameters.keys().all(|name|
                    crate::resolved_features::selections::variable_fillet_dimension_index_for_feature(record, name.as_str()).is_some())) {
                return None;
            }
            let mut stations = Vec::new();
            for (index, point) in points.as_slice().iter().enumerate() {
                let (radius_parameter, position_parameter) = if explicit {
                    let radius_name = format!("Radius{index}");
                    let position_name = format!("Position{index}");
                    let radius = record
                        .parameters
                        .get(radius_name.as_str())
                        .and_then(|value| {
                            crate::history::literals::parse_positive_length_mm(value)
                        })?;
                    let position = record
                        .parameters
                        .get(position_name.as_str())?
                        .trim()
                        .parse::<f64>()
                        .ok()?;
                    if radius.get() != point.radius.get() || position != point.parameter.get() {
                        return None;
                    }
                    (
                        context.entries.owned(&feature.id, &radius_name).cloned(),
                        context.entries.owned(&feature.id, &position_name).cloned(),
                    )
                } else {
                    let mut candidates = record.parameters.iter().filter(|(name, value)| {
                        crate::resolved_features::selections::variable_fillet_dimension_index_for_feature(record, name.as_str()).is_some()
                            && crate::history::literals::parse_positive_dimension_length_mm(value)
                                .is_some_and(|radius| radius.get() == point.radius.get())
                    });
                    let (name, _) = candidates.next()?;
                    if candidates.next().is_some() {
                        return None;
                    }
                    (
                        context.entries.owned(&feature.id, name.as_str()).cloned(),
                        None,
                    )
                };
                if let Some(id) = &radius_parameter {
                    bound.insert(id.clone(), Quantity::LENGTH);
                }
                if let Some(id) = &position_parameter {
                    bound.insert(id.clone(), Quantity::REAL);
                }
                stations.push(ValueStation {
                    at: StationAt::Parameter {
                        along: Along::Chain {},
                        fraction: position_parameter
                            .map_or(Dimension::Literal(point.parameter), Dimension::Parameter),
                    },
                    value: radius_parameter
                        .map_or(Dimension::Literal(point.radius), Dimension::Parameter),
                });
            }
            FilletSize::Variable(Stations {
                points: stations,
                law: None,
                chain_start: None,
            })
        }
        _ => return None,
    };
    Some((
        Fillet {
            sets: vec![FilletSet::Edges {
                edges,
                section: FilletSection {
                    size: Some(size),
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
        bound,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::OrderedSelection;
    use cadmpeg_ir::features::selections::{GeneratedEdgeRef, NonEmptyMembers, SelectionReference};

    #[test]
    fn generated_edges_keep_their_owner_and_native_name() {
        let producer = FeatureId::mint("sldprt:model:feature#producer").unwrap();
        let consumer = FeatureId::mint("sldprt:model:feature#consumer").unwrap();
        let edge = GeneratedEdgeRef::new(producer.clone(), "local-edge".into()).unwrap();
        let source = EdgeSelection::Generated {
            edges: NonEmptyMembers::one(edge),
            native: SelectionReference::new("edge-group".into()).unwrap(),
        };
        let order = HashMap::from([(producer.clone(), 0), (consumer.clone(), 1)]);
        let selected: OrderedSelection = edges(&source, &consumer, &order).unwrap();
        let Picks::Named(picks) = selected.picks else {
            panic!("expected named edge")
        };
        assert!(
            matches!(&picks.as_slice()[0].target, PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id == &producer)
        );
        assert!(
            matches!(&picks.as_slice()[0].native, Some(NativeName { value: NativeNameValue::Text(name), .. }) if name.as_str() == "local-edge")
        );
        assert!(
            edges::<cadmpeg_ir::design::selection::Ordered>(&source, &producer, &order).is_none()
        );
    }
}
