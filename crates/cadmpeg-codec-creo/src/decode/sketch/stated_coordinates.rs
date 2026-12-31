// SPDX-License-Identifier: Apache-2.0
//! Section coordinates that relation rows, reference lines, and line
//! directions state.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::super::feature_history::dimensions::{
    feature_relation_table_complete, linear_dimension_measurement_value,
};
use super::axis::SectionAxis;
use super::equations_coordinate::{
    approximately_equal, solve_section_coordinate_equations, SectionCoordinateEquation,
    SectionCoordinateVariable,
};
use super::equations_scalar::next_connected_component;
use super::radii::section_relation_length_dimension;
use super::skamp::section_line_fixed_coordinate;
use crate::decode::sketch_transfer::constraints::{
    relation_incidences, section_linear_distance_vectors,
};
use crate::feature::definitions::{
    FeatureDefinition, FeatureRelation, FeatureSegment, FeatureSegmentKind, ReferencePlanes,
    SectionReferenceSegment,
};
use crate::feature::segment_rows::SegmentRow;

/// `second - first` along one axis, as a relation row states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct StatedDifference {
    pub(super) first: u32,
    pub(super) second: u32,
    pub(super) axis: SectionAxis,
    pub(super) delta: f64,
}

impl StatedDifference {
    pub(super) fn equation(self) -> SectionCoordinateEquation {
        SectionCoordinateEquation::point_difference(self.first, self.second, self.axis, self.delta)
    }
}

/// The coordinate differences of a relation table.
#[derive(Debug, Default)]
pub(super) struct StatedDifferences {
    /// Differences of relations that no inactive incidence disables.
    pub(super) active: Vec<StatedDifference>,
    /// Differences of relations that an inactive incidence disables.
    pub(super) inactive: Vec<StatedDifference>,
}

pub(super) fn stated_differences(
    definition: &FeatureDefinition,
    ambiguous_point_ids: &BTreeSet<u32>,
) -> StatedDifferences {
    let incidences = relation_incidences(definition);
    let mut stated = StatedDifferences::default();
    for relation in definition
        .relations
        .iter()
        .filter(|table| feature_relation_table_complete(table))
        .flat_map(|table| &table.rows)
    {
        let Some(difference) = stated_difference(definition, relation) else {
            continue;
        };
        if [difference.first, difference.second]
            .iter()
            .any(|point| ambiguous_point_ids.contains(point))
        {
            continue;
        }
        if incidences.disabled(relation.relation_id) {
            stated.inactive.push(difference);
        } else {
            stated.active.push(difference);
        }
    }
    stated
}

fn stated_difference(
    definition: &FeatureDefinition,
    relation: &FeatureRelation,
) -> Option<StatedDifference> {
    if relation.relation_type != 0 {
        return None;
    }
    let vectors = relation.operand_vectors?;
    let [[Some(first), Some(second), None, Some(1)], selectors, coefficients] = vectors else {
        return None;
    };
    if first == second {
        return None;
    }
    let axis = match selectors {
        [Some(0), Some(0), Some(0), Some(0)] => SectionAxis::U,
        [Some(1), Some(1), Some(0), Some(1)] => SectionAxis::V,
        _ => return None,
    };
    let undimensioned = relation.sign == 0
        && relation.dimension_id.is_none()
        && coefficients == [Some(15), Some(16), Some(15), Some(24)];
    if !undimensioned && !section_linear_distance_vectors(vectors) {
        return None;
    }
    let magnitude = || {
        section_relation_length_dimension(definition, relation)
            .and_then(linear_dimension_measurement_value)
            .filter(|value| *value >= 0.0)
    };
    let delta = match relation.sign {
        0 => 0.0,
        1 => magnitude()?,
        -1 => -magnitude()?,
        _ => return None,
    };
    Some(StatedDifference {
        first,
        second,
        axis,
        delta,
    })
}

/// The coordinate that both ends of a line share because one component of its
/// stored unit direction is zero.
fn section_line_direction_fixed_coordinate(segment: &FeatureSegment) -> Option<SectionAxis> {
    if !matches!(segment.kind, FeatureSegmentKind::Line(_)) {
        return None;
    }
    match segment.directions {
        [Some(0), Some(0), _] => None,
        [Some(0), _, _] => Some(SectionAxis::U),
        [_, Some(0), _] => Some(SectionAxis::V),
        _ => None,
    }
}

/// The fixed coordinates that the stored lines of the section references give
/// to the end points of their segments.
///
/// The ends of a stored line are not the ends of its segment. Only the
/// coordinate that both stored ends share is a coordinate of the segment.
fn reference_line_coordinates(
    definition: &FeatureDefinition,
    segments: &[&FeatureSegment],
) -> Vec<(u32, SectionAxis, f64)> {
    let (Some(table), Some(section)) = (&definition.segments, &definition.section_3d) else {
        return Vec::new();
    };
    let ReferencePlanes::Positional(references) = &section.reference_planes else {
        return Vec::new();
    };
    let mut coordinates = Vec::new();
    for line in references.iter().filter_map(|row| row.line.as_ref()) {
        let external_id = match line.segment {
            SectionReferenceSegment::ExternalId(external_id) => external_id,
            SectionReferenceSegment::RowOrdinal(ordinal) => {
                match table.rows.at(index_from_u32(ordinal)) {
                    Some(SegmentRow::Ordinary(row)) if table.is_complete() => row.external_id,
                    _ => continue,
                }
            }
        };
        let Some(segment) = segments
            .iter()
            .find(|segment| segment.external_id == external_id)
        else {
            continue;
        };
        let Some(axis) = section_line_fixed_coordinate(definition, segment)
            .or_else(|| section_line_direction_fixed_coordinate(segment))
        else {
            continue;
        };
        let [first, second] = line.ends.map(|end| end[axis.index()]);
        if !approximately_equal(first, second) {
            continue;
        }
        coordinates.extend(segment.point_ids().map(|point| (point, axis, first)));
    }
    coordinates
}

/// Append the equations that line directions and reference lines state.
///
/// The equations that are already there have priority. An equation that
/// disagrees with stored coordinates, or that belongs to a group of coordinates
/// that loses a solved value, is withdrawn with a loss.
pub(super) fn append_line_evidence(
    ctx: &DecodeContext<'_>,
    definition: &FeatureDefinition,
    segments: &[&FeatureSegment],
    stored_coordinates: &BTreeMap<SectionCoordinateVariable, f64>,
    equations: &mut Vec<SectionCoordinateEquation>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut evidence = Vec::new();
    for segment in segments {
        if section_line_fixed_coordinate(definition, segment).is_some() {
            continue;
        }
        if let Some(axis) = section_line_direction_fixed_coordinate(segment) {
            let [first, second] = segment.point_ids();
            evidence.push(SectionCoordinateEquation::point_difference(
                first, second, axis, 0.0,
            ));
        }
    }
    evidence.extend(
        reference_line_coordinates(definition, segments)
            .into_iter()
            .map(|(point, axis, value)| SectionCoordinateEquation::point_value(point, axis, value)),
    );
    if evidence.is_empty() {
        return Ok(());
    }
    let (mut withdrawn, evidence): (Vec<_>, Vec<_>) = evidence
        .into_iter()
        .partition(|equation| contradicts_stored(equation, stored_coordinates));
    let solved = solve_section_coordinate_equations(ctx, equations, stored_coordinates)?;
    let established = equations.len();
    equations.extend(evidence.iter().cloned());
    let extended = solve_section_coordinate_equations(ctx, equations, stored_coordinates)?;
    let mut lost = BTreeSet::new();
    for (&point, coordinates) in &solved {
        for (axis, value) in SectionAxis::ALL.into_iter().zip(coordinates) {
            let kept = extended
                .get(&point)
                .and_then(|coordinates| coordinates[axis.index()]);
            if value.is_some() && kept.is_none() {
                lost.insert((point, axis));
            }
        }
    }
    if !lost.is_empty() {
        let mut adjacency = BTreeMap::<SectionCoordinateVariable, BTreeSet<_>>::new();
        for equation in equations.iter() {
            for &variable in equation.terms.keys() {
                adjacency
                    .entry(variable)
                    .or_default()
                    .extend(equation.terms.keys().copied());
            }
        }
        let mut contradicted = BTreeSet::new();
        while let Some(component) = next_connected_component(&mut lost, |variable| {
            adjacency.get(variable).into_iter().flatten().copied()
        }) {
            contradicted.extend(component);
        }
        equations.truncate(established);
        let (contradicting, kept): (Vec<_>, Vec<_>) = evidence.into_iter().partition(|equation| {
            equation
                .terms
                .keys()
                .any(|variable| contradicted.contains(variable))
        });
        withdrawn.extend(contradicting);
        equations.extend(kept);
    }
    if !withdrawn.is_empty() {
        losses.push(
            crate::loss::CreoLossCode::SectionLineEvidenceContradiction.note(format!(
                "Section definition {} at offset {} leaves out {} coordinates that line directions and reference lines state, because its other rows contradict them",
                definition.identity.id(),
                definition.offset,
                withdrawn.len(),
            )),
        );
    }
    Ok(())
}

/// Whether stored coordinates give every term of `equation` and refute it.
fn contradicts_stored(
    equation: &SectionCoordinateEquation,
    stored_coordinates: &BTreeMap<SectionCoordinateVariable, f64>,
) -> bool {
    let mut positive = 0.0_f64;
    let mut negative = equation.rhs;
    for (variable, coefficient) in &equation.terms {
        let Some(value) = stored_coordinates.get(variable) else {
            return false;
        };
        if *coefficient < 0.0 {
            negative -= coefficient * value;
        } else {
            positive += coefficient * value;
        }
    }
    !approximately_equal(positive, negative)
}

/// Fill coordinates that the active constraints leave open from the relations
/// that an inactive incidence disables.
///
/// A coordinate that `solved` has does not change.
pub(super) fn complete_from_inactive_relations(
    ctx: &DecodeContext<'_>,
    definition: &FeatureDefinition,
    mut equations: Vec<SectionCoordinateEquation>,
    stored_coordinates: &BTreeMap<(u32, SectionAxis), f64>,
    inactive: &[StatedDifference],
    mut solved: BTreeMap<u32, [Option<f64>; 2]>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<u32, [Option<f64>; 2]>, CodecError> {
    let open = inactive.iter().any(|difference| {
        [difference.first, difference.second].iter().any(|point| {
            solved
                .get(point)
                .and_then(|coordinates| coordinates[difference.axis.index()])
                .is_none()
        })
    });
    if !open {
        return Ok(solved);
    }
    for (&point, coordinates) in &solved {
        for (axis, value) in SectionAxis::ALL.into_iter().zip(coordinates) {
            if let Some(value) = *value {
                equations.push(SectionCoordinateEquation::point_value(point, axis, value));
            }
        }
    }
    equations.extend(inactive.iter().map(|difference| difference.equation()));
    let assumed = solve_section_coordinate_equations(ctx, &equations, stored_coordinates)?;
    let mut filled = BTreeSet::new();
    for (point, coordinates) in assumed {
        let known = solved.entry(point).or_insert([None; 2]);
        for (known, value) in known.iter_mut().zip(coordinates) {
            if known.is_none() && value.is_some() {
                *known = value;
                filled.insert(point);
            }
        }
    }
    if !filled.is_empty() {
        losses.push(
            crate::loss::CreoLossCode::SectionInactiveRelationAssumed.note(format!(
                "Section definition {} at offset {} takes coordinates of {} points from relations of inactive incidences; assumed that the saved section satisfies these relations",
                definition.identity.id(),
                definition.offset,
                filled.len()
            )),
        );
    }
    Ok(solved)
}

#[cfg(test)]
mod tests;
