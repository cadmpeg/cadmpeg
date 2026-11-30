// SPDX-License-Identifier: Apache-2.0
//! Typed edge treatments from decoded feature operands.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::{
    FeatureDefinition, FeatureId, FeatureOperation as OldOperation, ParameterId,
};
use cadmpeg_ir::scalar::{Angle, Length};

use super::read::selections::StoredEdge;
use super::swept::{self, Context};
use crate::records;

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

/// The edges `record` stores: each vector by the names of the two faces
/// beside its edge and the two at its ends, else by its path in the result
/// that holds it. A record with no vector states the text of its own.
fn edges<O: MemberOrder>(
    owner: &FeatureId,
    record: Option<&records::Feature>,
    context: &Context<'_>,
    order: &HashMap<FeatureId, usize>,
) -> Option<Selection<O>> {
    let stored = record.and_then(|record| context.read.edges(record));
    let (picks, native) = match stored {
        Some(stored) => {
            let precedes = |feature: &FeatureId| order.get(feature) < order.get(owner);
            let mut picks = Vec::new();
            for edge in &stored.vectors {
                let picked = pick(edge, context, precedes)?;
                if !picks.contains(&picked) {
                    picks.push(picked);
                }
            }
            (Picks::Named(Members::new(picks).ok()?), Some(stored.native))
        }
        None => (
            Picks::Unread,
            record.and_then(|record| record.properties.get("Edges").cloned()),
        ),
    };
    Some(Selection {
        at: Anchor::Input,
        picks,
        native: native.and_then(|native| vec![native].try_into().ok()),
    })
}

fn pick(
    edge: &StoredEdge<'_>,
    context: &Context<'_>,
    precedes: impl Fn(&FeatureId) -> bool,
) -> Option<Picked> {
    let name = |list: &Vec<u32>| context.names.face(list, &precedes);
    if let [faces @ .., _, _] = edge.hops {
        let names = |lists: &[Vec<u32>]| lists.iter().map(name).collect::<Option<BTreeSet<_>>>();
        let ends = &edge.hops[faces.len()..];
        if let (2, Some(faces), Some(ends)) = (faces.len(), names(faces), names(ends)) {
            let mut picked = super::sketch::pick(PickTarget::Entity(TopoName::Bounded {
                faces,
                ends,
                index: None,
            }));
            picked.native = Some(super::names::native(&edge.hops.concat()));
            return Some(picked);
        }
    }
    let within = edge
        .owner
        .and_then(|owner| context.features.get(owner))
        .filter(|feature| precedes(feature));
    let mut picked = super::sketch::pick(PickTarget::Native {
        within: within.cloned().map(NativeOwner::Feature),
    });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(edge.path.as_str())?),
    });
    Some(picked)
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
    let record = context.read.record(feature);
    let edges = edges(&feature.id, record, context, order)?;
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
    let record = context.read.record(feature);
    let edges = edges(&feature.id, record, context, order)?;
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
                        fraction: Some(
                            position_parameter
                                .map_or(Dimension::Literal(point.parameter), Dimension::Parameter),
                        ),
                    },
                    value: Some(
                        radius_parameter
                            .map_or(Dimension::Literal(point.radius), Dimension::Parameter),
                    ),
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
