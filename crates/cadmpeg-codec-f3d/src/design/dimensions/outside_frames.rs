// SPDX-License-Identifier: Apache-2.0
//! What a typed-reference dimension frame outside the payloads of the dimension
//! companions adds to the dimensions of a document (DR-1285).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;

use super::{
    angle_statement, constraint_parameters, is_outside_each_payload, measured_value,
    owned_parameters, repeated_measure_members, repeats_size, same_statement, text_style,
    DimensionConstraintInputs, RepeatedMeasure, ReplacedMeasures, TypedFrameConflicts,
    DRIVEN_TEXT_STYLE, MM_PER_CM,
};
use crate::design::sketches::{
    SketchAxis, SketchConstraint, SketchConstraintDefinition as Definition, SketchEntity,
};
use crate::design::solved_relation::points_close;

const EPS_DRIVEN_ANGLE_VALUE: f64 = 1.0e-9;

/// The entities of a relation that a dimension frame can state. `None` for
/// another definition.
fn measured_entities(definition: &Definition) -> Option<Vec<&SketchEntityId>> {
    Some(match definition {
        Definition::Distance { entities, .. } => entities.iter().collect(),
        Definition::LinearDiameter {
            entities: [first, second],
            ..
        }
        | Definition::Angle { first, second, .. } => vec![first, second],
        Definition::DistanceLoci { first, second, .. }
        | Definition::HorizontalDistance { first, second, .. }
        | Definition::VerticalDistance { first, second, .. } => {
            [first, second].map(SketchLocus::entity).to_vec()
        }
        Definition::AngleToAxis { entity, .. }
        | Definition::Radius { entity, .. }
        | Definition::Diameter { entity, .. }
        | Definition::MajorRadius { entity, .. }
        | Definition::MinorRadius { entity, .. } => vec![entity],
        Definition::Offset { pairs, .. } => pairs
            .iter()
            .flat_map(|pair| [&pair.source, &pair.result])
            .collect(),
        _ => return None,
    })
}

/// The pairs of members whose distance a relation states, and the axis along
/// which it measures them. `None` for another definition.
fn measured_pairs(definition: &Definition) -> Option<(Option<SketchAxis>, Vec<[SketchLocus; 2]>)> {
    let entity = |id: &SketchEntityId| SketchLocus::Entity(id.clone());
    let (axis, [first, second]) = match definition {
        Definition::Offset { pairs, .. } => {
            let pairs = pairs
                .iter()
                .map(|pair| [entity(&pair.source), entity(&pair.result)]);
            return Some((None, pairs.collect()));
        }
        Definition::Distance { entities, .. } => {
            let [first, second] = entities.as_slice() else {
                return None;
            };
            (None, [entity(first), entity(second)])
        }
        Definition::DistanceLoci { first, second, .. } => (None, [first.clone(), second.clone()]),
        Definition::HorizontalDistance { first, second, .. } => (
            Some(SketchAxis::Horizontal),
            [first.clone(), second.clone()],
        ),
        Definition::VerticalDistance { first, second, .. } => {
            (Some(SketchAxis::Vertical), [first.clone(), second.clone()])
        }
        _ => return None,
    };
    Some((axis, vec![[first, second]]))
}

/// Whether `stated` is the angle `settled` with a sector that `settled` does not
/// have.
fn adds_a_sector(settled: &Definition, stated: &Definition) -> bool {
    let (Some((parameter, lines, None)), Some((of, between, Some(_)))) =
        (angle_statement(settled), angle_statement(stated))
    else {
        return false;
    };
    of == parameter && between == lines
}

/// Which relations the frames outside the payloads may state.
struct Admission<'a> {
    spatial: &'a HashSet<SketchId>,
    entities: HashMap<&'a SketchEntityId, &'a SketchEntity>,
    groups: HashSet<&'a str>,
    /// The frames that name fewer than two members.
    searched: HashSet<&'a str>,
}

impl Admission<'_> {
    fn is_in(&self, entity: &SketchEntityId, sketch: &SketchId) -> bool {
        self.entities
            .get(entity)
            .is_some_and(|entity| entity.sketch == *sketch)
    }

    /// The position of a point or of an end of a line.
    fn position(&self, locus: &SketchLocus) -> Option<Point2> {
        let curve = self.entities.get(locus.entity())?.geometry.curve()?;
        match (locus, curve) {
            (SketchLocus::Entity(_), PlanarCurve::Point(at))
            | (SketchLocus::Start(_), PlanarCurve::Line { start: at, .. })
            | (SketchLocus::End(_), PlanarCurve::Line { end: at, .. }) => Some(at.get()),
            _ => None,
        }
    }

    /// Whether two members of a distance are one entity, or points or line ends
    /// at one position.
    fn is_one_member(&self, a: &SketchLocus, b: &SketchLocus, linear_tolerance: f64) -> bool {
        a == b
            || self
                .position(a)
                .zip(self.position(b))
                .is_some_and(|(a, b)| points_close(a, b, linear_tolerance))
    }

    /// Whether the relation `settled` states the relation `stated` of a frame. An
    /// offset states the distance of each of its pairs.
    fn agrees(
        &self,
        settled: &SketchConstraint,
        stated: &SketchConstraint,
        linear_tolerance: f64,
    ) -> bool {
        if same_statement(&settled.definition, &stated.definition) {
            return true;
        }
        let (Some((axis, pairs)), Some((stated_axis, stated_pairs))) = (
            measured_pairs(&settled.definition),
            measured_pairs(&stated.definition),
        ) else {
            return false;
        };
        let is_one = |a: &SketchLocus, b: &SketchLocus| self.is_one_member(a, b, linear_tolerance);
        settled.sketch == stated.sketch
            && axis == stated_axis
            && constraint_parameters(&settled.definition)
                .eq(constraint_parameters(&stated.definition))
            && stated_pairs.iter().all(|[first, second]| {
                pairs.iter().any(|[third, fourth]| {
                    is_one(first, third) && is_one(second, fourth)
                        || is_one(first, fourth) && is_one(second, third)
                })
            })
    }

    fn is_of_group(&self, constraint: &SketchConstraint) -> bool {
        constraint
            .native_ref
            .as_deref()
            .is_some_and(|group| self.groups.contains(group))
    }

    /// Whether `settled` has no relation in the neutral form, and no locus group
    /// states it.
    fn yields(&self, settled: &SketchConstraint) -> bool {
        !self.is_of_group(settled)
            && (matches!(settled.definition, Definition::Native { .. })
                || repeated_measure_members(&settled.definition).is_some())
    }

    /// Whether the relation `stated` of a frame is stated. `settled` are the
    /// constraints of its parameters without the frames outside the payloads.
    fn admits(&self, stated: &SketchConstraint, settled: &[&SketchConstraint]) -> bool {
        let is_planar =
            |sketch: &SketchId| *sketch == stated.sketch && !self.spatial.contains(sketch);
        let is_searched_offset = matches!(stated.definition, Definition::Offset { .. })
            && stated
                .native_ref
                .as_deref()
                .is_some_and(|frame| self.searched.contains(frame));
        is_planar(&stated.sketch)
            && measured_entities(&stated.definition).is_some_and(|entities| {
                entities
                    .iter()
                    .all(|entity| self.is_in(entity, &stated.sketch))
            })
            && settled.iter().all(|constraint| {
                let is_native = matches!(constraint.definition, Definition::Native { .. });
                is_planar(&constraint.sketch)
                    && (is_native || self.yields(constraint) && !is_searched_offset)
            })
    }
}

/// Add the relations of the frames outside the payloads to `settled`, the
/// dimensions of the document without these frames. `read` are its dimensions
/// with them. Each constraint of `settled` stays, except those that
/// [`Admission::yields`] accepts for a relation that [`Admission::admits`].
pub(super) fn add_relations(
    inputs: &DimensionConstraintInputs<'_>,
    settled: (Vec<SketchConstraint>, TypedFrameConflicts),
    read: Vec<SketchConstraint>,
    spatial: &HashSet<SketchId>,
    linear_tolerance: f64,
) -> (Vec<SketchConstraint>, TypedFrameConflicts) {
    let (mut constraints, mut conflicts) = settled;
    let outside = inputs
        .annotation_frames
        .iter()
        .filter(|frame| is_outside_each_payload(frame));
    let admission = Admission {
        spatial,
        entities: inputs
            .entities
            .iter()
            .map(|entity| (entity.id(), entity))
            .collect(),
        groups: inputs.groups.iter().map(|group| &*group.id).collect(),
        searched: outside
            .clone()
            .filter(|frame| {
                let members = frame.operands().iter();
                members
                    .filter(|operand| operand.geometry_record_index.is_some())
                    .count()
                    < 2
            })
            .map(|frame| frame.id.as_str())
            .collect(),
    };
    let outside = outside
        .map(|frame| frame.id.as_str())
        .collect::<HashSet<_>>();
    give_driving_states(&mut constraints, &read, spatial);

    let mut by_parameter = HashMap::<_, Vec<_>>::new();
    for (at, constraint) in constraints.iter().enumerate() {
        for parameter in constraint_parameters(&constraint.definition) {
            by_parameter.entry(parameter).or_default().push(at);
        }
    }
    let mut stated = Vec::new();
    let mut statements = HashMap::<cadmpeg_ir::design::ids::ParameterId, bool>::new();
    for constraint in read {
        let Some(frame) = constraint
            .native_ref
            .clone()
            .filter(|frame| outside.contains(frame.as_str()))
        else {
            continue;
        };
        for parameter in constraint_parameters(&constraint.definition) {
            statements
                .entry(parameter.clone())
                .and_modify(|only| *only = false)
                .or_insert(true);
        }
        stated.push((frame, constraint));
    }
    let mut yielding = HashSet::new();
    let mut added = Vec::new();
    for (frame, constraint) in stated {
        let parameters = constraint_parameters(&constraint.definition).collect::<Vec<_>>();
        if parameters.is_empty() {
            continue;
        }
        let own = parameters
            .iter()
            .filter_map(|parameter| by_parameter.get(parameter))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let settled = own.iter().map(|at| &constraints[*at]).collect::<Vec<_>>();
        let is_only = parameters
            .iter()
            .all(|parameter| statements.get(*parameter) == Some(&true));
        if !is_only || !admission.admits(&constraint, &settled) {
            let is_stated = settled
                .iter()
                .any(|other| admission.agrees(other, &constraint, linear_tolerance));
            if settled
                .iter()
                .any(|other| adds_a_sector(&other.definition, &constraint.definition))
            {
                conflicts.unused_sectors.push(frame);
            } else if !settled.is_empty() && !is_stated {
                conflicts.kept.push(frame);
            }
            continue;
        }
        let yields = own
            .into_iter()
            .filter(|at| admission.yields(&constraints[*at]))
            .collect::<Vec<_>>();
        let measures = yields
            .iter()
            .filter_map(|at| {
                let settled = &constraints[*at];
                Some(RepeatedMeasure {
                    constraint: settled.id.as_str().to_owned(),
                    members: repeated_measure_members(&settled.definition)?,
                })
            })
            .collect::<Vec<_>>();
        if !measures.is_empty() {
            conflicts.replaced.push(ReplacedMeasures {
                frame,
                measures: measures.into(),
            });
        }
        yielding.extend(yields);
        added.push(constraint);
    }
    let mut indices = 0..constraints.len();
    constraints.retain(|_| indices.next().is_some_and(|at| !yielding.contains(&at)));
    constraints.extend(added);
    conflicts.kept.sort();
    conflicts.unused_sectors.sort();
    conflicts.replaced.sort_by(|a, b| a.frame.cmp(&b.frame));
    conflicts.other_values = frames_of_other_values(inputs, &constraints, linear_tolerance);
    conflicts.other_values.retain(|frame| {
        let reported = [&conflicts.kept, &conflicts.unused_sectors];
        reported
            .iter()
            .all(|frames| frames.binary_search(frame).is_err())
    });
    (constraints, conflicts)
}

/// Give each constraint without a driving state the state that `read` gives its
/// parameter. A repeated radius or diameter and a parameter with a constraint in
/// a sketch of `spatial` take none.
fn give_driving_states(
    constraints: &mut [SketchConstraint],
    read: &[SketchConstraint],
    spatial: &HashSet<SketchId>,
) {
    let driving = read
        .iter()
        .filter_map(|constraint| Some((constraint, constraint.driving?)))
        .flat_map(|(constraint, driving)| {
            constraint_parameters(&constraint.definition).map(move |parameter| (parameter, driving))
        })
        .collect::<HashMap<_, _>>();
    let is_spatial = constraints
        .iter()
        .filter(|constraint| spatial.contains(&constraint.sketch))
        .flat_map(|constraint| constraint_parameters(&constraint.definition))
        .cloned()
        .collect::<HashSet<_>>();
    for constraint in constraints
        .iter_mut()
        .filter(|constraint| constraint.driving.is_none() && !repeats_size(&constraint.definition))
    {
        constraint.driving = constraint_parameters(&constraint.definition)
            .filter(|parameter| !is_spatial.contains(*parameter))
            .find_map(|parameter| driving.get(parameter).copied());
    }
}

/// The driven frames outside the payloads whose measured value is not the
/// stored value of their parameter, where `constraints` keep another relation of
/// that parameter.
fn frames_of_other_values(
    inputs: &DimensionConstraintInputs<'_>,
    constraints: &[SketchConstraint],
    linear_tolerance: f64,
) -> Vec<String> {
    let mut related = HashMap::<_, Vec<_>>::new();
    for constraint in constraints {
        if !matches!(constraint.definition, Definition::Native { .. }) {
            for parameter in constraint_parameters(&constraint.definition) {
                related
                    .entry(parameter)
                    .or_default()
                    .push(constraint.native_ref.as_deref());
            }
        }
    }
    let owned = owned_parameters(inputs.owners);
    let parameters = inputs
        .parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                (native_stream(&parameter.id)?, parameter.record_index),
                parameter,
            ))
        })
        .collect::<HashMap<_, _>>();
    let states_other_value = |frame: &DesignDimensionAnnotationFrame| {
        let scope = native_stream(&frame.id)?;
        let record_index = *owned.get(&(scope, frame.governing_owner_record_index))?;
        let parameter = *parameters.get(&(scope, record_index))?;
        let bytes = frame.annotation_bytes();
        let measured = measured_value(bytes, parameter)?;
        let stored = parameter.evaluated_value().get();
        let differs = if parameter.dimension_kind().as_str() == "Angular Dimension" {
            (measured - stored).abs() > EPS_DRIVEN_ANGLE_VALUE
        } else {
            (measured - stored * MM_PER_CM).abs() > linear_tolerance
        };
        let keeps_another = related
            .get(&crate::record_ids::neutral_parameter_id(parameter))?
            .iter()
            .any(|native_ref| *native_ref != Some(frame.id.as_str()));
        Some(differs && keeps_another && text_style(bytes, parameter)? == DRIVEN_TEXT_STYLE)
    };
    let mut found = inputs
        .annotation_frames
        .iter()
        .filter(|frame| is_outside_each_payload(frame) && states_other_value(frame) == Some(true))
        .map(|frame| frame.id.clone())
        .collect::<Vec<_>>();
    found.sort();
    found
}
