// SPDX-License-Identifier: Apache-2.0
//! The parameters that the records of a Fusion design state (f3d.md §3.1).

pub(crate) mod lex;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::graph::closing_edges;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::dimensions::frame_readings;
use crate::design::feature_project::axis_bindings::{AxisBinding, AxisBindings};
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::{self, document_prefix, native_stream};
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
};

pub(crate) use cadmpeg_f3d_native::records::DESIGN_LENGTH_TO_MILLIMETRE;

fn design_scalar<T>(
    parameter: &DesignParameter,
    unit_ok: fn(&str) -> bool,
    scale: f64,
    wrap: fn(f64) -> Option<T>,
) -> Option<T> {
    (parameter
        .unit()
        .map(|field| field.value.as_str())
        .is_some_and(unit_ok))
    .then(|| wrap(parameter.evaluated_value().get() * scale))
    .flatten()
}

pub(super) fn design_length(parameter: &DesignParameter) -> Option<cadmpeg_ir::scalar::Length> {
    design_scalar(
        parameter,
        design_length_unit,
        DESIGN_LENGTH_TO_MILLIMETRE,
        cadmpeg_ir::scalar::Length::new,
    )
}

pub(super) fn design_angle(parameter: &DesignParameter) -> Option<cadmpeg_ir::scalar::Angle> {
    design_scalar(
        parameter,
        design_angle_unit,
        1.0,
        cadmpeg_ir::scalar::Angle::new,
    )
}

pub(crate) fn design_length_unit(unit: &str) -> bool {
    matches!(unit, "mm" | "cm" | "m" | "in" | "ft")
}

pub(crate) fn design_angle_unit(unit: &str) -> bool {
    matches!(unit, "deg" | "rad")
}

pub(crate) fn design_no_unit(unit: &str) -> bool {
    unit == "No Units"
}

pub(super) fn design_dimension_unit(parameter: &DesignParameter) -> bool {
    let unit = parameter.unit().map(|field| field.value.as_str());
    if parameter.source_kind_str().starts_with("Linear Dimension")
        || parameter.source_kind_str().starts_with("Radius Dimension")
        || parameter.source_kind_str().starts_with("Radial Dimension")
        || parameter
            .source_kind_str()
            .starts_with("Diameter Dimension")
    {
        return unit.is_some_and(design_length_unit);
    }
    if parameter.source_kind_str().starts_with("Angular Dimension") {
        return unit.is_some_and(design_angle_unit);
    }
    if parameter.source_kind_str().starts_with("Tangent Dimension") {
        return unit.is_some_and(design_length_unit);
    }
    false
}

pub(crate) fn has_untyped_unit(parameter: &DesignParameter) -> bool {
    parameter.text_value().is_none()
        && parameter
            .unit()
            .map(|field| field.value.as_str())
            .is_some_and(|unit| {
                !design_length_unit(unit) && !design_angle_unit(unit) && !design_no_unit(unit)
            })
}

#[derive(Default)]
pub(crate) struct Inputs<'a> {
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) companions: &'a [DesignParameterCompanion],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) ordinals: ScopeOrder<'a>,
    pub(crate) annotation_frames: &'a [DesignDimensionAnnotationFrame],
    pub(crate) presentation_frames: &'a [DesignDimensionPresentationFrame],
}

pub(crate) fn item_owners(timelines: &[DesignFeatureTimeline]) -> HashSet<(&str, u64, u64)> {
    timelines
        .iter()
        .filter_map(|timeline| Some((native_stream(timeline.id())?, timeline)))
        .flat_map(|(stream, timeline)| {
            timeline
                .item_parameter_owners()
                .map(move |(item, owner)| (stream, item, owner))
        })
        .collect()
}

pub(crate) fn sketch_owners<'a>(
    owners: &'a [DesignParameterOwner],
    frames: &'a [DesignDimensionAnnotationFrame],
) -> HashMap<(&'a str, u32), u32> {
    let unscoped = owners
        .iter()
        .filter(|owner| owner.is_unscoped())
        .filter_map(|owner| Some((native_stream(owner.id())?, owner.record_index())))
        .collect::<HashSet<_>>();
    let mut named = HashMap::new();
    for frame in frames {
        let Some(stream) = native_stream(&frame.id) else {
            continue;
        };
        let key = (stream, frame.governing_owner_record_index);
        if unscoped.contains(&key) {
            insert_consistent(&mut named, key, frame.owner_reference);
        }
    }
    named
        .into_iter()
        .filter_map(|(owner, sketch)| Some((owner, sketch?)))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Owner {
    Document,
    Feature(FeatureId),
    Unresolved(u32),
}

impl Owner {
    pub(crate) fn feature(&self) -> Option<&FeatureId> {
        match self {
            Self::Feature(feature) => Some(feature),
            Self::Document | Self::Unresolved(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Host {
    Hole(FeatureId),
    Item(FeatureId),
    Joint {
        feature: FeatureId,
        created_together: bool,
    },
}

impl Host {
    pub(crate) fn feature(&self) -> &FeatureId {
        match self {
            Self::Hole(feature) | Self::Item(feature) | Self::Joint { feature, .. } => feature,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Text(String),
    Number {
        value: FiniteReal,
        unit: Option<String>,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Display {
    Diameter,
    Radius,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Driven {
    pub(crate) measured: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    pub(crate) record: String,
    pub(crate) owner: Owner,
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Value,
    pub(crate) display: Option<Display>,
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) role: Option<String>,
    pub(crate) host: Option<Host>,
    pub(crate) comment: Option<String>,
    pub(crate) driven: Option<Driven>,
}

impl Parameter {
    pub(crate) fn quantity(&self) -> Option<(Quantity, FiniteReal)> {
        let Value::Number { value, unit } = &self.value else {
            return None;
        };
        match unit.as_deref() {
            None => Some((Quantity::REAL, *value)),
            Some(unit) if design_no_unit(unit) => Some((Quantity::REAL, *value)),
            Some(unit) if design_length_unit(unit) => Some((
                Quantity::LENGTH,
                FiniteReal::new(value.get() * DESIGN_LENGTH_TO_MILLIMETRE)?,
            )),
            Some(unit) if design_angle_unit(unit) => Some((Quantity::ANGLE, *value)),
            Some(_) => None,
        }
    }
}

const OPERAND_ROLES: [&str; 4] = ["OffsetX", "OffsetY", "OffsetZ", "AngleZ"];

pub(crate) fn read(inputs: &Inputs<'_>, losses: &mut Vec<LossNote>) -> Vec<Parameter> {
    let mut features = HashMap::new();
    let mut feature_order = HashMap::new();
    for scope in inputs.scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        if let Some(ordinal) = inputs.ordinals.positions.get(&(stream, scope.record_index)) {
            let feature = crate::record_ids::neutral_feature_id(scope);
            features.insert((stream, scope.record_index), feature.clone());
            feature_order.insert(feature, *ordinal);
        }
    }
    for (&(stream, envelope), &origin) in &inputs.ordinals.datum_envelopes {
        if let Some(feature) = features.get(&(stream, origin)).cloned() {
            features.entry((stream, envelope)).or_insert(feature);
        }
    }
    let mut item_hosts = HashMap::new();
    for (&(stream, operation), &item) in &inputs.ordinals.operations {
        if let Some(feature) = features.get(&(stream, operation)).cloned() {
            item_hosts.insert((stream, item), Host::Item(feature.clone()));
            features.insert((stream, item), feature);
        }
    }
    let hole_threads = hole_threads(inputs.scopes);
    let mut joint_origins = HashMap::new();
    let mut origins_of_joints = HashMap::<_, Vec<_>>::new();
    for ((stream, origin), joint_record) in operand_origins(inputs.scopes) {
        let key = (stream, origin.record_index);
        let joint_key = (stream, joint_record);
        let Some(joint) = features.get(&joint_key).cloned() else {
            continue;
        };
        if features.contains_key(&key) {
            continue;
        }
        let feature = crate::record_ids::neutral_feature_id(origin);
        if let Some(ordinal) = feature_order.get(&joint).copied() {
            feature_order.insert(feature.clone(), ordinal);
        }
        origins_of_joints
            .entry(joint_key)
            .or_default()
            .push(origin.record_index);
        joint_origins.insert(key, (origin, feature, joint, joint_key));
    }
    let created_together = joints_created_with_origins(inputs, &origins_of_joints);
    let owners = inputs
        .owners
        .iter()
        .filter_map(|owner| Some(((native_stream(owner.id())?, owner.record_index()), owner)))
        .collect::<HashMap<_, _>>();
    let axes = AxisBindings::new(inputs.parameters, inputs.owners, inputs.scopes);
    let by_record = inputs
        .parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                (native_stream(&parameter.id)?, parameter.record_index),
                parameter,
            ))
        })
        .collect::<HashMap<_, _>>();
    let unique_names = cadmpeg_core::decode::unique_keys(
        inputs
            .parameters
            .iter()
            .filter(|parameter| NonBlankString::new(parameter.name().to_owned()).is_some())
            .filter_map(|parameter| Some((native_stream(&parameter.id)?, parameter.name()))),
    );
    let readings = frame_readings(
        inputs.presentation_frames,
        inputs.annotation_frames,
        inputs.owners,
        &by_record,
    );
    let mut parameters = inputs
        .parameters
        .iter()
        .map(|record| {
            let stream = native_stream(&record.id).unwrap_or(ids::DEFAULT_STREAM);
            let owner_record = record.owner_record_index().and_then(|index| {
                match axes.owner(stream, index, record.record_index) {
                    AxisBinding::OutsideAxis => owners.get(&(stream, index)).copied(),
                    AxisBinding::Bound(owner) => Some(owner),
                    AxisBinding::Unresolved => {
                        losses.push(F3dLossCode::FeatureWorkAxisBindingUnresolved.note(format!(
                            "WorkAxis parameter {} retains its literal definition with an unresolved owner because its same-stream parameter/owner chain is ambiguous or incompatible.",
                            record.id
                        )));
                        None
                    }
                }
            });
            let bound = owner_record.and_then(|owner| {
                let feature = features.get(&(stream, owner.scope_record_index()))?;
                Some((owner.local_ordinal(), feature))
            });
            let operand = owner_record.and_then(|owner| {
                if !unique_names.contains(&(stream, record.name())) {
                    return None;
                }
                let role = (0..)
                    .zip(OPERAND_ROLES)
                    .find(|(_, role)| *role == record.source_kind_str())?
                    .0;
                let (_, feature, joint, joint_key) = joint_origins
                    .get(&(stream, owner.scope_record_index()))
                    .filter(|(origin, ..)| origin.names_owner(owner))?;
                Some((role, feature, joint, joint_key))
            });
            let bound = bound.or_else(|| operand.map(|(role, feature, ..)| (role, feature)));
            let host = owner_record
                .and_then(|owner| hole_threads.get(&(stream, owner.scope_record_index())))
                .and_then(|&hole| features.get(&(stream, hole)))
                .cloned()
                .map(Host::Hole)
                .or_else(|| {
                    operand.map(|(.., joint, joint_key)| Host::Joint {
                        feature: joint.clone(),
                        created_together: created_together.contains(joint_key),
                    })
                })
                .or_else(|| {
                    let owner = owner_record?;
                    item_hosts
                        .get(&(stream, owner.scope_record_index()))
                        .cloned()
                });
            let scopeless = owner_record.is_some_and(DesignParameterOwner::is_unscoped);
            let owner = match (record.owner_record_index(), bound) {
                (_, Some((_, feature))) => Owner::Feature(feature.clone()),
                (Some(_), None) if scopeless || record.flags().detached => Owner::Document,
                (Some(index), None) => Owner::Unresolved(index),
                (None, None) => Owner::Document,
            };
            let value = match record.text_value() {
                Some(text) => Value::Text(text.to_owned()),
                None => Value::Number {
                    value: record.evaluated_value(),
                    unit: record.unit().map(|unit| unit.value.to_string()),
                },
            };
            let reading = native_stream(&record.id)
                .and_then(|stream| readings.get(&(stream, record.record_index)));
            let driven = record.driving() == Some(false)
                || reading.is_some_and(|reading| reading.driven);
            Parameter {
                id: crate::record_ids::neutral_parameter_id(record),
                record: record.id.clone(),
                owner,
                ordinal: bound.map_or(record.source_ordinal, |(ordinal, _)| ordinal),
                name: record.name().to_owned(),
                expression: record.expression().to_owned(),
                value,
                display: if record.source_kind_str().contains("Diameter Dimension") {
                    Some(Display::Diameter)
                } else if record.source_kind_str().contains("Radius Dimension") {
                    Some(Display::Radius)
                } else {
                    None
                },
                dependencies: Vec::new(),
                role: (record.kind() != DesignParameterKind::User)
                    .then(|| record.source_kind_str().to_owned()),
                host,
                comment: record.comment().map(str::to_owned),
                driven: driven.then(|| Driven {
                    measured: reading.and_then(|reading| reading.measured),
                }),
            }
        })
        .collect::<Vec<_>>();
    bind_names(&mut parameters, &feature_order);
    open_cycles(&mut parameters, losses);
    parameters.sort_by(|left, right| left.id.cmp(&right.id));
    parameters
}

fn open_cycles(parameters: &mut [Parameter], losses: &mut Vec<LossNote>) {
    let by_id = parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| (&parameter.id, index))
        .collect::<HashMap<_, _>>();
    let owner = |index: usize| {
        let parameter = &parameters[index];
        (
            document_prefix(&parameter.record),
            parameter.owner.feature(),
        )
    };
    let needed = |index: usize| {
        let needed = parameters[index].dependencies.iter();
        needed
            .filter_map(|id| by_id.get(id).copied())
            .filter(move |&needed| owner(needed) == owner(index))
    };
    let place = |index: usize| (parameters[index].ordinal, &parameters[index].id);
    let closing = closing_edges(parameters.len(), needed, place)
        .into_iter()
        .map(|(index, needed)| (index, parameters[needed].id.clone()))
        .collect::<Vec<_>>();
    for (index, needed) in closing {
        parameters[index].dependencies.retain(|id| *id != needed);
        losses.push(F3dLossCode::ParameterDependencyCycleBroken.note(format!(
            "Parameter {} dropped cyclic dependency on {} to break a same-owner expression cycle.",
            parameters[index].id, needed
        )));
    }
}

fn joints_created_with_origins<'a>(
    inputs: &Inputs<'a>,
    origins: &HashMap<(&'a str, u32), Vec<u32>>,
) -> HashSet<(&'a str, u32)> {
    let mut lists = HashMap::<(&str, u32), Vec<u32>>::new();
    for owner in inputs.owners {
        if let Some(stream) = native_stream(owner.id()) {
            lists
                .entry((stream, owner.scope_record_index()))
                .or_default()
                .push(owner.record_index());
        }
    }
    let mut created = HashMap::<&str, HashMap<u32, NonZeroU64>>::new();
    for companion in inputs.companions {
        if let Some(stream) = native_stream(companion.id()) {
            created
                .entry(stream)
                .or_default()
                .insert(companion.owner_record_index(), companion.timestamp_micros());
        }
    }
    let one_run = |stream: &str, joint: u32, origins: &[u32]| -> Option<bool> {
        let created = created.get(stream)?;
        let mut owners = HashSet::new();
        for scope in std::iter::once(&joint).chain(origins) {
            owners.extend(lists.get(&(stream, *scope))?);
        }
        let times = owners
            .iter()
            .map(|owner| created.get(owner))
            .collect::<Option<Vec<_>>>()?;
        let span = *times.iter().min()?..=*times.iter().max()?;
        Some(
            created
                .iter()
                .all(|(owner, time)| owners.contains(owner) || !span.contains(&time)),
        )
    };
    origins
        .iter()
        .filter(|(&(stream, joint), origins)| one_run(stream, joint, origins) == Some(true))
        .map(|(&joint, _)| joint)
        .collect()
}

fn hole_threads(scopes: &[DesignParameterScope]) -> HashMap<(&str, u32), u32> {
    let holes = scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::Hole)
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
        .collect::<HashSet<_>>();
    let undecoded = scopes
        .iter()
        .filter(|scope| {
            scope.kind() == DesignFeatureKind::Thread && scope.thread_construction().is_none()
        })
        .filter_map(|scope| native_stream(&scope.id))
        .collect::<HashSet<_>>();
    let mut named = HashMap::<(&str, u32), Vec<u32>>::new();
    for thread in scopes {
        let Some(stream) = native_stream(&thread.id).filter(|stream| !undecoded.contains(stream))
        else {
            continue;
        };
        let Some(hole) = thread
            .thread_construction()
            .and_then(|construction| construction.form.hole_reference())
        else {
            continue;
        };
        let hole = hole.value.get();
        if holes.contains(&(stream, hole)) {
            named
                .entry((stream, hole))
                .or_default()
                .push(thread.record_index);
        }
    }
    named
        .into_iter()
        .filter_map(|((stream, hole), threads)| match threads[..] {
            [thread] => Some(((stream, thread), hole)),
            _ => None,
        })
        .collect()
}

fn operand_origins(scopes: &[DesignParameterScope]) -> Vec<((&str, &DesignParameterScope), u32)> {
    let mut joints = HashMap::<(&str, u32), HashMap<u32, DesignFeatureKind>>::new();
    for joint in scopes {
        let (Some(stream), Some(alignment)) =
            (native_stream(&joint.id), joint.assembly_alignment())
        else {
            continue;
        };
        let named = alignment
            .operand_frames()
            .into_iter()
            .flatten()
            .map(|frame| frame.reference_record_index)
            .chain(
                alignment
                    .additional_members
                    .iter()
                    .map(|member| member.frame.reference_record_index),
            )
            .chain(alignment.joint_origin_scope_record_index());
        for origin in named {
            joints
                .entry((stream, origin))
                .or_default()
                .insert(joint.record_index, joint.kind());
        }
    }
    scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::JointOrigin)
        .filter_map(|origin| {
            let stream = native_stream(&origin.id)?;
            let joints = joints.get(&(stream, origin.record_index))?;
            let mut joints = joints.iter();
            match (joints.next(), joints.next()) {
                (Some((&joint, DesignFeatureKind::Assemble)), None) => {
                    Some(((stream, origin), joint))
                }
                _ => None,
            }
        })
        .collect()
}

fn bind_names(parameters: &mut [Parameter], feature_order: &HashMap<FeatureId, u64>) {
    let mut document = HashMap::<(&str, &str), Option<usize>>::new();
    let mut local = HashMap::<(&str, &FeatureId, &str), Option<usize>>::new();
    let mut owned = HashMap::<(&str, &str), Vec<usize>>::new();
    for (index, parameter) in parameters.iter().enumerate() {
        let Some(stream) = native_stream(&parameter.record) else {
            continue;
        };
        let name = parameter.name.as_str();
        match &parameter.owner {
            Owner::Feature(feature) => {
                cadmpeg_core::decode::insert_unique(&mut local, (stream, feature, name), index);
                owned.entry((stream, name)).or_default().push(index);
            }
            Owner::Document => {
                cadmpeg_core::decode::insert_unique(&mut document, (stream, name), index);
            }
            Owner::Unresolved(_) => {}
        }
    }
    let order = |index: usize| {
        parameters[index]
            .owner
            .feature()
            .and_then(|owner| feature_order.get(owner))
    };
    for candidates in owned.values_mut() {
        candidates.sort_unstable_by_key(|&index| {
            let position = order(index);
            (position.is_none(), position)
        });
    }
    let dependencies = parameters
        .iter()
        .map(|parameter| {
            let mut dependencies = Vec::new();
            let Some(stream) = native_stream(&parameter.record)
                .filter(|_| !matches!(parameter.owner, Owner::Unresolved(_)))
            else {
                return dependencies;
            };
            let mut seen = HashSet::new();
            for name in expression_identifiers(&parameter.expression) {
                if !seen.insert(name) {
                    continue;
                }
                let owner = parameter.owner.feature();
                let found = owner
                    .and_then(|consumer| local.get(&(stream, consumer, name)))
                    .or_else(|| document.get(&(stream, name)))
                    .copied()
                    .unwrap_or_else(|| {
                        let candidates = owned.get(&(stream, name))?;
                        let first = *candidates.first()?;
                        if let Some(&second) = candidates.get(1) {
                            let consumer = feature_order.get(owner?)?;
                            if order(first)? >= consumer
                                || order(second).is_some_and(|at| at < consumer)
                            {
                                return None;
                            }
                        }
                        Some(first)
                    });
                let Some(found) = found.map(|found| &parameters[found].id) else {
                    continue;
                };
                if found != &parameter.id {
                    dependencies.push(found.clone());
                }
            }
            dependencies
        })
        .collect::<Vec<_>>();
    for (parameter, dependencies) in parameters.iter_mut().zip(dependencies) {
        parameter.dependencies = dependencies;
    }
}

pub(crate) fn expression_identifiers(expression: &str) -> impl Iterator<Item = &str> {
    lex::lex(expression).filter_map(|(_, word, kind)| (kind == lex::Kind::Name).then_some(word))
}

const FUSION_UNITS: [cadmpeg_ir::design::units::UnitSymbol; 7] = [
    cadmpeg_ir::design::units::UnitSymbol::Mm,
    cadmpeg_ir::design::units::UnitSymbol::Cm,
    cadmpeg_ir::design::units::UnitSymbol::M,
    cadmpeg_ir::design::units::UnitSymbol::In,
    cadmpeg_ir::design::units::UnitSymbol::Ft,
    cadmpeg_ir::design::units::UnitSymbol::Deg,
    cadmpeg_ir::design::units::UnitSymbol::Rad,
];

pub(crate) fn fusion_unit(
    unit: &cadmpeg_ir::design::units::Unit,
    quantity: Quantity,
) -> Option<cadmpeg_ir::design::units::UnitSymbol> {
    unit.symbol()
        .filter(|symbol| FUSION_UNITS.contains(symbol) && symbol.canonical().1 == quantity)
}

pub(crate) fn quantity_literal(
    value: f64,
    unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> Option<String> {
    let factor = unit.map_or(1.0, |unit| unit.canonical().0);
    let number = value / factor;
    let text = cadmpeg_ir::design::expr::format_number(number.abs()).ok()?;
    let sign = if number < 0.0 { "-" } else { "" };
    Some(match unit {
        Some(unit) => format!("{sign}{text} {}", unit.name()),
        None => format!("{sign}{text}"),
    })
}

pub(crate) fn fusion_literal(value: f64, unit: &cadmpeg_ir::design::units::Unit) -> Option<String> {
    use cadmpeg_ir::design::units::UnitSymbol;
    if unit.0.is_empty() {
        return cadmpeg_ir::design::expr::format_number(value).ok();
    }
    let symbol = unit.symbol()?;
    if FUSION_UNITS.contains(&symbol) {
        return Some(format!(
            "{} {}",
            cadmpeg_ir::design::expr::format_number(value).ok()?,
            symbol.name()
        ));
    }
    let (scale, quantity) = symbol.canonical();
    let written = match quantity {
        Quantity::LENGTH => UnitSymbol::Mm,
        Quantity::ANGLE => UnitSymbol::Rad,
        _ => return None,
    };
    quantity_literal(value * scale, Some(written))
}
