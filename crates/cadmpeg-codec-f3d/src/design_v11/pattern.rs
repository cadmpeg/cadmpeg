// SPDX-License-Identifier: Apache-2.0
//! Rectangular patterns in the v11 design layer (§6.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::{AxisValue, Construction};
use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::body::{PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    LinearLayout, LinearRun, PatternLayout, PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::body::{input, Source, MM_PER_CM};
use super::parameters::OwnerPlace;
use super::pattern_layouts::{apply_suppressed, check_suppressed_in_run, PatternOptions};
use super::read::AxisHolder;
use crate::design::feature_project::pattern_seeds::{
    payload_conflicts, BODY_SEED, FACE_SEED, FEATURE_SEED,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::mesh_operation::DesignMeshSettings;
use cadmpeg_f3d_native::records::feature::patterns::{
    suppressed_instance_position, DesignRectangularPatternConstruction,
    DesignRectangularPatternDirection, DesignRectangularPatternInstances,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};

const EPS_DIRECTION_AGREEMENT: f64 = 1e-9;

pub(crate) fn type_counts<'a>(
    features: impl IntoIterator<Item = &'a Feature>,
    scopes: &[DesignParameterScope],
    parameters: &mut [DesignParameter],
    places: &HashMap<String, OwnerPlace>,
) {
    let mut by_id = HashMap::new();
    for scope in scopes {
        cadmpeg_core::decode::insert_unique(&mut by_id, scope.id.as_str(), scope);
    }
    for feature in features {
        let Some(Some(scope)) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|native| by_id.get(native))
        else {
            continue;
        };
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) else {
            continue;
        };
        let rectangular = scope
            .rectangular_pattern_construction()
            .map(|stored| stored.owner_record_indices);
        let circular = scope
            .circular_pattern_construction()
            .map(|stored| stored.count_record_index);
        let counts = match (rectangular, circular, scope.payload()) {
            (Some([u, v, ..]), _, _) => vec![(0, Some(u)), (1, Some(v))],
            (None, Some(count), _) => vec![(0, Some(count))],
            (None, None, DesignScopePayload::PathPattern(_)) => vec![(0, None)],
            (None, None, DesignScopePayload::Native(_)) => {
                match scope.mesh_operation.as_ref().map(|stored| stored.settings) {
                    Some(DesignMeshSettings::Reduce {
                        face_count_owner: Some(count),
                        ..
                    }) => vec![(0, Some(count))],
                    _ => continue,
                }
            }
            _ => continue,
        };
        for (ordinal, record) in counts {
            let mut matching = parameters
                .iter_mut()
                .filter(|parameter| {
                    parameter.owner.as_ref() == Some(&ParameterOwner::Feature(feature.id.clone()))
                        && parameter
                            .native_ref
                            .as_ref()
                            .and_then(|id| places.get(id.as_str()))
                            .is_some_and(|place| {
                                place.list.0 == stream
                                    && place.list.1 == scope.record_index
                                    && match record {
                                        Some(record) => place.owner_index == record,
                                        None => {
                                            place.ordinal == ordinal
                                                && has_role(parameter, "countU")
                                        }
                                    }
                            })
                })
                .collect::<Vec<_>>();
            if let [parameter] = matching.as_mut_slice() {
                type_count(parameter, places);
            }
        }
    }
}

pub(crate) fn type_sketch_counts(
    sketches: &crate::design::sketches::Sketches,
    parameters: &mut [DesignParameter],
    places: &HashMap<String, OwnerPlace>,
) {
    use crate::design::sketches::SketchConstraintDefinition as Kind;
    let counts = sketches
        .constraints
        .iter()
        .flat_map(|constraint| match &constraint.definition {
            Kind::CircularPattern { pattern } => vec![pattern.count_parameter.as_ref()],
            Kind::RectangularPattern { pattern } => pattern
                .directions
                .iter()
                .map(|direction| direction.count_parameter.as_ref())
                .collect(),
            _ => Vec::new(),
        })
        .flatten()
        .collect::<std::collections::HashSet<_>>();
    for parameter in parameters
        .iter_mut()
        .filter(|parameter| counts.contains(&parameter.id))
    {
        type_count(parameter, places);
    }
}

pub(super) fn has_role(parameter: &DesignParameter, role: &str) -> bool {
    parameter
        .source_settings
        .get(&cadmpeg_ir::codec_name!("f3d:role"))
        .and_then(NativeOption::literal_text)
        == Some(role)
}

fn type_count(parameter: &mut DesignParameter, places: &HashMap<String, OwnerPlace>) -> bool {
    if !matches!(
        parameter.kind,
        Some(ValueKind::Quantity(Quantity::REAL) | ValueKind::Native(_))
    ) || parameter.unit.is_some()
    {
        return false;
    }
    let value = match &parameter.value {
        Some(ParameterValue::Number(_)) => {
            let Some(raw) = parameter
                .native_ref
                .as_ref()
                .and_then(|id| places.get(id.as_str()))
                .map(|place| place.evaluated.get())
            else {
                return false;
            };
            if raw.fract() != 0.0 {
                return false;
            }
            let Some(integer) = cadmpeg_core::convert::truncate_f64_to_i64(raw) else {
                return false;
            };
            Some(ParameterValue::Integer(integer))
        }
        None => None,
        _ => return false,
    };
    parameter.kind = Some(ValueKind::Integer);
    parameter.unit = None;
    parameter.value = value;
    true
}

pub(super) fn rectangular(
    stored: &DesignRectangularPatternConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let active = stored.active_directions();
    let generated = displacement(stored, 1)
        .filter(|_| active[0] != active[1])
        .and_then(UnitVector3::normalized_by_reciprocal);
    let payload = stored.secondary_direction();
    let mut records = stored.directions().iter();
    let [first, second] = [0, 1].map(|axis| {
        let (record, direction) = if axis == 1 && payload.is_some() {
            let direction = payload.and_then(|payload| {
                UnitVector3::normalized(Vector3::from(payload.value.map(FiniteReal::get)))
            });
            (None, direction)
        } else {
            let record = (active[axis] || payload.is_some())
                .then(|| records.next())
                .flatten();
            let settled = generated.is_some() && active[axis];
            let direction = record.and_then(|record| own_direction(record, settled, source));
            (record, direction)
        };
        let direction = direction.map(|direction| {
            let extent = [stored.u_extent(), stored.v_extent()][axis];
            if extent < 0.0 {
                direction.negated()
            } else {
                direction
            }
        });
        let generated = generated.filter(|_| active[axis]);
        if let (Some(generated), Some(record)) = (generated, direction) {
            if crate::design::face_resolve::parallel_vectors(
                generated.into(),
                record.into(),
                EPS_DIRECTION_AGREEMENT,
            ) != Some(cadmpeg_ir::topology::Sense::Forward)
            {
                source.assume(
                    F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees,
                    "the direction is that of the generated instances, and the direction record states another one",
                );
            }
        }
        let direction = generated.or(direction);
        if stored.distribution().is_none()
            && stored.instances().is_none()
            && active[axis]
            && !source.assumed.iter().any(|loss| {
                loss.code == F3dLossCode::FeatureRectangularPatternDistanceFormAssumed.kind()
            })
        {
            source.assume(
                F3dLossCode::FeatureRectangularPatternDistanceFormAssumed,
                "no distribution block and no generated instance states whether a distance is a spacing or a total extent, and it is read as a spacing",
            );
        }
        run(stored, axis, record, direction, source)
    });
    let second = second?;
    let layout = PatternLayout::Linear(LinearLayout::repeating(first?, Some(second)));
    let run = source.scope.component_pattern.as_ref();
    let is_component_pattern = run.is_some()
        || matches!(
            stored.instances(),
            Some(DesignRectangularPatternInstances::Components { .. })
        );
    let distribution = stored.distribution();
    let compute_option = distribution.map(|d| d.compute_option.value);
    let suppressed = distribution.map(|d| d.suppressed.value.as_slice());
    let sides_stated = (0..2).all(|axis| !active[axis] || symmetric(stored, axis).is_some());
    if is_component_pattern {
        let mut native_options = NativeOptions::new();
        if !sides_stated {
            source.unstated("the sides of the runs");
        }
        match compute_option {
            Some(option) => insert_compute_option(&mut native_options, option),
            None => source.unstated(COMPUTE_OPTION),
        }
        check_suppressed_in_run(run, suppressed, source);
        let index = |position| match (run, active) {
            (Some(run), _) => keyed_instance(stored, run.key(position)?),
            (None, [true, false]) => instance(stored, [position, 0]),
            (None, [false, true]) => instance(stored, [0, position]),
            (None, _) => None,
        };
        let instances = super::place::instances(index, source);
        return Some(super::place::pattern(
            layout,
            instances,
            native_options,
            source,
        ));
    }
    let mut seeds = super::pattern_layouts::seeds(source);
    if let Some(conflicts) = distribution
        .and_then(|distribution| payload_conflicts(distribution, Some(seed_kind(&seeds))))
    {
        source.assume(
            F3dLossCode::FeaturePatternPayloadSeedUnconfirmed,
            format_args!(
                "the seeds are those of the operand groups, and pattern payload record {} {conflicts}",
                distribution.map_or(0, |d| d.record_index)
            ),
        );
    }
    let instances = apply_suppressed(suppressed, |key| keyed_instance(stored, key), None, source);
    let mut options = PatternOptions::default();
    if !sides_stated {
        source.unstated("the sides of the runs");
    }
    match compute_option {
        Some(option) => state_compute_option(option, &mut seeds, &mut options, source),
        None => source.unstated(COMPUTE_OPTION),
    }
    Some(super::pattern_layouts::pattern(
        seeds, layout, instances, options,
    ))
}

/// The operand that a pattern without a read payload does not state.
pub(super) const COMPUTE_OPTION: &str = "the Compute option";

pub(super) fn seed_kind(seeds: &PatternSeeds) -> u32 {
    match seeds {
        PatternSeeds::Faces(_) => FACE_SEED,
        PatternSeeds::Features { .. } => FEATURE_SEED,
        PatternSeeds::Bodies { .. } => BODY_SEED,
    }
}

pub(super) fn state_compute_option(
    option: u32,
    seeds: &mut PatternSeeds,
    [native_options, source_settings]: &mut PatternOptions,
    source: &mut Source<'_>,
) {
    let options = match (seeds, option) {
        (PatternSeeds::Features { method, .. }, 1) => {
            *method = Some(PatternMethod::Identical);
            return;
        }
        (PatternSeeds::Features { method, .. }, 0 | 2) => {
            *method = Some(PatternMethod::Adjust { against: None });
            if option == 0 {
                source.assume(
                    F3dLossCode::FeaturePatternOptimizedComputeAssumed,
                    "the stored Compute option is Optimized, and the pattern is read as the Adjust method",
                );
            }
            return;
        }
        (PatternSeeds::Bodies { .. }, _) => source_settings,
        _ => native_options,
    };
    insert_compute_option(options, option);
}

pub(super) fn insert_compute_option(options: &mut NativeOptions, option: u32) {
    options.insert(
        cadmpeg_ir::codec_name!("f3d:compute_option"),
        NativeOption::Integer(Dimension::Literal(i64::from(option))),
    );
}

fn keyed_instance(
    stored: &DesignRectangularPatternConstruction,
    key: u32,
) -> Option<InstanceIndex> {
    instance(stored, suppressed_instance_position(key)?)
}

pub(super) fn alternating(steps: i32) -> i32 {
    if steps % 2 == 0 {
        steps / 2
    } else {
        // The negative of `steps / 2 + 1`.
        !(steps / 2)
    }
}

fn instance(
    stored: &DesignRectangularPatternConstruction,
    position: [u32; 2],
) -> Option<InstanceIndex> {
    let counts = [stored.u_count(), stored.v_count()];
    let index = [0, 1].map(|axis| {
        let position = i32::try_from(position[axis])
            .ok()
            .filter(|_| position[axis] < counts[axis])?;
        if position == 0 {
            return Some(0);
        }
        let symmetric = symmetric(stored, axis)?;
        Some(if symmetric {
            alternating(position).checked_neg()?
        } else {
            position
        })
    });
    Some(InstanceIndex(vec![index[0]?, index[1]?]))
}

fn symmetric(stored: &DesignRectangularPatternConstruction, axis: usize) -> Option<bool> {
    if let Some(distribution) = stored.distribution() {
        let sides = [&distribution.symmetric, &distribution.symmetric_two];
        return Some(sides[axis].value);
    }
    if stored.active_directions() != [axis == 0, axis == 1] {
        return None;
    }
    let first = displacement(stored, 1)?;
    let second = displacement(stored, 2)?;
    Some(first.dot(second) < 0.0)
}

fn displacement(stored: &DesignRectangularPatternConstruction, position: usize) -> Option<Vector3> {
    let mut frames = stored.instances()?.frames();
    let seed = &frames.next()?.transform.value;
    let instance = &frames.nth(position.checked_sub(1)?)?.transform.value;
    Some(Vector3::new(
        instance[0][3] - seed[0][3],
        instance[1][3] - seed[1][3],
        instance[2][3] - seed[2][3],
    ))
}

/// The direction of `record` in the frame of the component of the pattern. The
/// two places beside an edge of another component take it there. `settled` states
/// that the generated instances give the direction.
fn own_direction(
    record: &DesignRectangularPatternDirection,
    settled: bool,
    source: &mut Source<'_>,
) -> Option<UnitVector3> {
    let stored = record.direction()?;
    let mut located = source.scope.input_places.iter();
    let turned = located
        .find(|located| located.places.group_record_index == record.record_index)
        .and_then(|located| located.places.source.placement_in(&located.places.own))
        .and_then(|placement| placement.apply_vector(stored.into()))
        .and_then(|vector| UnitVector3::normalized(vector.get()))
        .filter(|turned| {
            crate::design::face_resolve::parallel_vectors(
                (*turned).into(),
                stored.into(),
                EPS_DIRECTION_AGREEMENT,
            ) != Some(cadmpeg_ir::topology::Sense::Forward)
        });
    let Some(turned) = turned else {
        return Some(stored);
    };
    if !settled {
        source.assume(
            F3dLossCode::FeatureDirectionFrameAssumed,
            format_args!(
                "direction record {} is assumed to store the direction in the frame of the component of its edge, and the direction is taken into the frame of the component of the pattern (DR-95)",
                record.record_index
            ),
        );
    }
    Some(turned)
}

/// The pick of the axis or sketch curve that the selection of `record` names,
/// unless the pattern's own component holds the entity and its line does not lie
/// along `direction`.
fn named_direction(
    record: &DesignRectangularPatternDirection,
    direction: Option<UnitVector3>,
    source: &mut Source<'_>,
) -> Option<Picked> {
    let named = source.read.direction_entity(
        source.scope,
        &record.selection_entity?,
        source.component,
        source.feature,
    )?;
    let along = |line: &AxisValue| {
        direction.is_some_and(|direction| {
            crate::design::face_resolve::parallel_vectors(
                direction.into(),
                line.direction.into(),
                EPS_DIRECTION_AGREEMENT,
            )
            .is_some()
        })
    };
    let elsewhere = matches!(named.holder, AxisHolder::Other { .. });
    let stands = named.line.is_none() || named.present_line().is_some_and(along);
    if named.straight == Some(false) || !(stands || elsewhere) {
        source.assume(
            F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees,
            format_args!(
                "the selection of direction record {} names an axis or a sketch line that does not lie along the direction; the direction pick stays native",
                record.record_index
            ),
        );
        return None;
    }
    if !stands {
        source.assume(
            F3dLossCode::FeaturePatternAxisComponentAssumed,
            "the component that holds the entity of the direction is assumed to have stood along the direction when the pattern was made (DR-95)",
        );
    }
    Some(named.pick(record.selection_record_index))
}

fn run(
    stored: &DesignRectangularPatternConstruction,
    axis: usize,
    record: Option<&DesignRectangularPatternDirection>,
    direction: Option<UnitVector3>,
    source: &mut Source<'_>,
) -> Option<LinearRun> {
    let adjacent = stored.distribution().map_or_else(
        || stored.instances().is_none(),
        |distribution| !distribution.total_extent.value,
    );
    let count = [stored.u_count(), stored.v_count()][axis];
    let extent = [stored.u_extent(), stored.v_extent()][axis].abs() * MM_PER_CM;
    let distance = source.owned(
        Length::new(extent)?,
        extent,
        Quantity::LENGTH,
        stored.owner_record_indices[axis.checked_add(2)?],
    );
    let count = source.counted(count, stored.owner_record_indices[axis]);
    let selection = match record {
        Some(record) => {
            let pick = source
                .read
                .pick(source.scope, record.selection_record_index);
            let native = pick.target == PickTarget::Native { within: None }
                && pick.witness.is_none()
                && pick.resolved.is_none();
            let named = native
                .then(|| named_direction(record, direction, source))
                .flatten();
            let pick = named.unwrap_or(pick);
            Some(source.selection(vec![pick], "a direction"))
        }
        None if stored.active_directions()[axis] && direction.is_none() => {
            Some(source.unread("a direction"))
        }
        None if direction.is_none() => Some(super::selections::unread()),
        None => None,
    };
    let inputs = selection
        .map(|selection| input(selection, None))
        .into_iter()
        .collect();
    Some(LinearRun {
        direction: Construction::new(inputs, direction),
        run: PatternRun::new(
            if adjacent {
                Spacing::Pitch {
                    count: Some(count),
                    pitch: Some(distance),
                }
            } else {
                Spacing::Span {
                    count: Some(count),
                    span: Some(distance),
                }
            },
            symmetric(stored, axis).map(|symmetric| {
                if symmetric {
                    RunSides::Symmetric {
                        count: Some(SymmetricMeasure::Total),
                        extent: (!adjacent).then_some(SymmetricMeasure::PerSide),
                    }
                } else {
                    RunSides::One
                }
            }),
        ),
    })
}

#[cfg(test)]
mod tests;
