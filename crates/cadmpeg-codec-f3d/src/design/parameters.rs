// SPDX-License-Identifier: Apache-2.0
//! The parameters that the records of a Fusion design state (f3d.md §3.1).

pub(crate) mod lex;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;

use cadmpeg_core::graph::closing_edges;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::dimensions::frame_readings;
use crate::design::feature_project::axis_bindings::{AxisBinding, AxisBindings};
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::ids::{self, document_prefix, native_stream};
use crate::loss::F3dLossCode;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
};

/// Millimetres per Design length unit (the Design stream stores centimetres).
pub(crate) const DESIGN_LENGTH_TO_MILLIMETRE: f64 = 10.0;

pub(super) fn design_length(parameter: &DesignParameter) -> Option<cadmpeg_ir::scalar::Length> {
    let value = parameter.evaluated_value().get() * 10.0;
    (parameter
        .unit()
        .map(|field| field.value.as_str())
        .is_some_and(design_length_unit))
    .then_some(cadmpeg_ir::scalar::Length::new(value)?)
}

pub(crate) fn design_length_unit(unit: &str) -> bool {
    matches!(unit, "mm" | "cm" | "m" | "in" | "ft")
}

pub(crate) fn design_angle_unit(unit: &str) -> bool {
    matches!(unit, "deg" | "rad")
}

/// Whether `unit` is the token of a parameter that has no unit.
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

/// Count parameters whose unit token has no settled neutral quantity kind.
pub(crate) fn untyped_parameter_unit_count(parameters: &[DesignParameter]) -> usize {
    parameters
        .iter()
        .filter(|parameter| {
            parameter.text_value().is_none()
                && parameter
                    .unit()
                    .map(|field| field.value.as_str())
                    .is_some_and(|unit| {
                        !design_length_unit(unit)
                            && !design_angle_unit(unit)
                            && !design_no_unit(unit)
                    })
        })
        .count()
}

/// The records that state the parameters.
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

/// The stream, item record, and owner record of each parameter owner that a
/// timeline item without a parameter scope names in its ordered reference
/// table.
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

/// The entity suffix of the sketch that the dimension frames of each parameter
/// owner without a scope name, by the stream and the record of the owner. An
/// owner whose frames name different sketches has none.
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
            named
                .entry(key)
                .and_modify(|sketch| {
                    if *sketch != Some(frame.owner_reference) {
                        *sketch = None;
                    }
                })
                .or_insert(Some(frame.owner_reference));
        }
    }
    named
        .into_iter()
        .filter_map(|(owner, sketch)| Some((owner, sketch?)))
        .collect()
}

/// What owns a parameter.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Owner {
    Document,
    Feature(FeatureId),
    /// The owner record index that leads to no feature.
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

/// The feature that uses a companion scope, which can have no timeline item.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Host {
    /// The Hole of the one Thread scope that names that Hole.
    Hole(FeatureId),
    /// The joint of the one joint scope whose decoded operand names a
    /// `JointOrigin` scope with no timeline position.
    Joint {
        feature: FeatureId,
        /// Whether one operation created the parameters of the joint and those
        /// of its joint origins.
        created_together: bool,
    },
}

impl Host {
    pub(crate) fn feature(&self) -> &FeatureId {
        match self {
            Self::Hole(feature) | Self::Joint { feature, .. } => feature,
        }
    }
}

/// The value that a parameter stores.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    Text(String),
    /// A number in database units.
    Number {
        value: FiniteReal,
        unit: Option<String>,
    },
}

/// The dimension presentation of a parameter.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Display {
    Diameter,
    Radius,
}

/// The parameter of a driven dimension.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Driven {
    /// The measured value that a frame of the dimension stores, in mm or rad.
    pub(crate) measured: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    /// The id of the parameter record.
    pub(crate) record: String,
    pub(crate) owner: Owner,
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Value,
    pub(crate) display: Option<Display>,
    /// The parameters that the expression names.
    pub(crate) dependencies: Vec<ParameterId>,
    /// The source kind of a model parameter.
    pub(crate) role: Option<String>,
    /// The feature that uses the scope that lists the owner record.
    pub(crate) host: Option<Host>,
    pub(crate) comment: Option<String>,
    pub(crate) driven: Option<Driven>,
}

impl Parameter {
    /// The stored number in mm, in rad, or without a unit, and its quantity.
    /// A number of another unit has none.
    pub(crate) fn quantity(&self) -> Option<(Quantity, FiniteReal)> {
        let Value::Number { value, unit } = &self.value else {
            return None;
        };
        match unit.as_deref() {
            None => Some((Quantity::REAL, *value)),
            Some(unit) if design_length_unit(unit) => Some((
                Quantity::LENGTH,
                FiniteReal::new(value.get() * DESIGN_LENGTH_TO_MILLIMETRE)?,
            )),
            Some(unit) if design_angle_unit(unit) => Some((Quantity::ANGLE, *value)),
            Some(_) => None,
        }
    }
}

/// The source kinds of the placement parameters of a joint operand, in the
/// order of their owner records.
const OPERAND_ROLES: [&str; 4] = ["OffsetX", "OffsetY", "OffsetZ", "AngleZ"];

/// The parameters that `inputs` state, in the order of their ids.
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
    let mut names = HashMap::<_, usize>::new();
    for parameter in inputs.parameters {
        if NonBlankString::new(parameter.name().to_owned()).is_none() {
            continue;
        }
        if let Some(stream) = native_stream(&parameter.id) {
            *names.entry((stream, parameter.name())).or_default() += 1;
        }
    }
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
                if names.get(&(stream, record.name())) != Some(&1) {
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
                });
            // The legacy 68-byte owner form names no scope.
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
    open_cycles(&mut parameters);
    parameters.sort_by(|left, right| left.id.cmp(&right.id));
    parameters
}

/// Drops from each dependency cycle of the parameters of one owner the
/// dependencies that close it.
fn open_cycles(parameters: &mut [Parameter]) {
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
    }
}

/// The joints of `origins` whose parameters, together with those of the joint
/// origins, are one uninterrupted run of the creation times of their stream.
/// Each parameter owner of the run has a companion with a creation time, and
/// the joint and each joint origin own at least one of them.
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

/// The Hole record of each Thread scope whose stored form names a Hole scope
/// of its stream that no other Thread scope names, by the stream and the
/// Thread record. A stream with an undecoded Thread scope has none.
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

/// The `Assemble` record that names each `JointOrigin` scope of its stream by
/// an operand frame or as its datum envelope, where no other joint scope names
/// it, by the stream and the `JointOrigin` scope.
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

/// Bind the names in each expression. A name is that of a parameter of the
/// same owner, else of the document, else of the one earlier feature that has
/// a parameter of that name. A unique model name also binds without an
/// earlier owner, but never across streams or past a shadowing ambiguity.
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
                local
                    .entry((stream, feature, name))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(index));
                owned.entry((stream, name)).or_default().push(index);
            }
            Owner::Document => {
                document
                    .entry((stream, name))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(index));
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
