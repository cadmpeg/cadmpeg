// SPDX-License-Identifier: Apache-2.0
//! Rectangular patterns in the v11 design layer (§6.5).

use cadmpeg_ir::design::construction::Construction;
use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, PatternMethod, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{
    LinearLayout, LinearRun, PatternLayout, PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::units::UnitVector3;

use super::body::{input, Source, MM_PER_CM};
use super::parameters::OwnerPlace;
use super::pattern_layouts::{pattern, seeds};
use crate::design::feature_project::pattern_seeds::{
    payload_conflicts, BODY_SEED, FACE_SEED, FEATURE_SEED,
};
use crate::loss::F3dLossCode;
use crate::records::feature::mesh_operation::DesignMeshSettings;
use crate::records::feature::patterns::{
    suppressed_instance_position, DesignRectangularPatternConstruction,
    DesignRectangularPatternDirection, DesignRectangularPatternInstances,
};
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};

const EPS_DIRECTION_AGREEMENT: f64 = 1e-9;

/// Give the parameters that state an instance count of a pattern or the face
/// count of a mesh reduction an integer value.
pub(crate) fn type_counts<'a>(
    features: impl IntoIterator<Item = &'a Feature>,
    scopes: &[DesignParameterScope],
    parameters: &mut [DesignParameter],
    places: &HashMap<String, OwnerPlace>,
) {
    let mut by_id = HashMap::new();
    for scope in scopes {
        by_id
            .entry(scope.id.as_str())
            .and_modify(|found| *found = None)
            .or_insert(Some(scope));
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
        let Some(stream) = crate::ids::native_stream(&scope.id) else {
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

/// Give the parameters that state an instance count of a sketch pattern an
/// integer value.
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

/// Whether the source stores `parameter` with the role `role`.
pub(super) fn has_role(parameter: &DesignParameter, role: &str) -> bool {
    matches!(
        parameter.source_settings.get(&cadmpeg_ir::codec_name!("f3d:role")),
        Some(NativeOption::Text(Dimension::Literal(name))) if name.as_str() == role
    )
}

fn type_count(parameter: &mut DesignParameter, places: &HashMap<String, OwnerPlace>) -> bool {
    if !matches!(
        parameter.kind,
        Some(ValueKind::Quantity(_) | ValueKind::Native(_))
    ) {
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
    let active = active(stored);
    // The first generated instance of one active direction states it.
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
            (
                record,
                record.and_then(DesignRectangularPatternDirection::direction),
            )
        };
        let direction = direction.map(|direction| {
            let extent = [stored.u_extent(), stored.v_extent()][axis];
            if extent < 0.0 {
                direction.negated()
            } else {
                direction
            }
        });
        if let (false, Some(record)) = (active[axis], record) {
            source.assume(
                F3dLossCode::FeatureRectangularPatternDirectionOneRecordAssumed,
                format_args!(
                    "direction record {} is read as the record of inactive direction one, because the payload names a record for it",
                    record.record_index
                ),
            );
        }
        let generated = generated.filter(|_| active[axis]);
        if let (Some(generated), Some(record)) = (generated, direction) {
            if 1.0 - Vector3::from(generated).dot(Vector3::from(record))
                > EPS_DIRECTION_AGREEMENT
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
    let layout = PatternLayout::Linear(LinearLayout {
        first: first?,
        seed_only: Some(Dimension::Literal(false)),
        second: Some(second?),
    });
    let mut native_options = NativeOptions::new();
    if let Some(DesignRectangularPatternInstances::Components { .. }) = stored.instances() {
        if let Some(distribution) = stored.distribution() {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:compute_option"),
                NativeOption::Integer(Dimension::Literal(i64::from(
                    distribution.compute_option.value,
                ))),
            );
        } else {
            source.unstated("the sides of the runs");
        }
        let index = |position| match active {
            [true, false] => instance(stored, [position, 0]),
            [false, true] => instance(stored, [0, position]),
            [_, _] => None,
        };
        return Some(super::place::pattern(layout, index, native_options, source));
    }
    let mut seeds = seeds(source);
    let mut instances = Vec::new();
    let mut source_settings = NativeOptions::new();
    match stored.distribution() {
        Some(distribution) => {
            let kind = match &seeds {
                PatternSeeds::Faces(_) => Some(FACE_SEED),
                PatternSeeds::Features { .. } => Some(FEATURE_SEED),
                PatternSeeds::Bodies { .. } => Some(BODY_SEED),
            };
            if let Some(conflicts) = payload_conflicts(distribution, kind) {
                source.assume(
                    F3dLossCode::FeaturePatternPayloadSeedUnconfirmed,
                    format_args!(
                        "the seeds are those of the operand groups, and pattern payload record {} {conflicts}",
                        distribution.record_index
                    ),
                );
            }
            state_compute_option(
                distribution.compute_option.value,
                &mut seeds,
                [&mut native_options, &mut source_settings],
                source,
            );
            for key in &distribution.suppressed.value {
                match suppressed_instance(stored, *key) {
                    Some(index) => instances.push(InstanceOverride {
                        index,
                        change: InstanceChange::Skipped,
                    }),
                    None => source.unstated("a suppressed instance"),
                }
            }
        }
        None => source.unstated("the sides of the runs"),
    }
    let mut operation = pattern(seeds, layout, instances, native_options);
    if let FeatureOperation::Pattern(pattern) = &mut operation {
        pattern.source_settings = source_settings;
    }
    Some(operation)
}

/// State a stored Compute option as the method of feature seeds. For face seeds
/// it is a native option, and for body seeds a source setting.
pub(super) fn state_compute_option(
    option: u32,
    seeds: &mut PatternSeeds,
    [native_options, source_settings]: [&mut NativeOptions; 2],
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
    options.insert(
        cadmpeg_ir::codec_name!("f3d:compute_option"),
        NativeOption::Integer(Dimension::Literal(i64::from(option))),
    );
}

/// The instance that a stored key suppresses: an odd position of a symmetric
/// direction lies along it, and an even one lies against it.
fn suppressed_instance(
    stored: &DesignRectangularPatternConstruction,
    key: u32,
) -> Option<InstanceIndex> {
    instance(stored, suppressed_instance_position(key)?)
}

/// The instance at `position` of the grid of the pattern.
fn instance(
    stored: &DesignRectangularPatternConstruction,
    position: [u32; 2],
) -> Option<InstanceIndex> {
    let counts = [stored.u_count(), stored.v_count()];
    let index = [0, 1].map(|axis| {
        let position = i32::try_from(position[axis])
            .ok()
            .filter(|_| position[axis] < counts[axis])?;
        let symmetric = symmetric(stored, axis).unwrap_or(false);
        Some(match (symmetric, position % 2) {
            (false, _) => position,
            (true, 0) => -(position / 2),
            (true, _) => position / 2 + 1,
        })
    });
    Some(InstanceIndex(vec![index[0]?, index[1]?]))
}

/// Whether the run of `axis` lies on both sides of its seed. The second
/// generated frame of the one active run lies opposite the first one where it
/// does.
fn symmetric(stored: &DesignRectangularPatternConstruction, axis: usize) -> Option<bool> {
    if let Some(distribution) = stored.distribution() {
        let sides = [&distribution.symmetric, &distribution.symmetric_two];
        return Some(sides[axis].value);
    }
    if active(stored) != [axis == 0, axis == 1] {
        return None;
    }
    let first = displacement(stored, 1)?;
    let second = displacement(stored, 2)?;
    Some(first.dot(second) < 0.0)
}

/// The displacement from the seed to the instance at `position` of the run.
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

/// The directions that the pattern repeats along.
fn active(stored: &DesignRectangularPatternConstruction) -> [bool; 2] {
    [
        (stored.u_count(), stored.u_extent()),
        (stored.v_count(), stored.v_extent()),
    ]
    .map(|(count, extent)| count > 1 && extent != 0.0)
}

/// The origin axis that the selection of a kind-`8` direction `record` names,
/// where `direction`, the direction of the run, lies along that axis. An axis
/// across the direction charges the disagreement of the record.
fn origin_axis(
    record: &DesignRectangularPatternDirection,
    direction: Option<UnitVector3>,
    source: &mut Source<'_>,
) -> Option<PrincipalEntity> {
    if record.selection_kind != 8 {
        return None;
    }
    let axis = source
        .read
        .origin_axis(source.scope, record.selection_identity?.value)?;
    let (entity, name, unit) = [
        (PrincipalEntity::XAxis, "X", Vector3::new(1.0, 0.0, 0.0)),
        (PrincipalEntity::YAxis, "Y", Vector3::new(0.0, 1.0, 0.0)),
        (PrincipalEntity::ZAxis, "Z", Vector3::new(0.0, 0.0, 1.0)),
    ]
    .get(axis)
    .copied()?;
    let along = direction.is_some_and(|direction| {
        1.0 - Vector3::from(direction).dot(unit).abs() <= EPS_DIRECTION_AGREEMENT
    });
    if !along {
        source.assume(
            F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees,
            format_args!(
                "the selection of direction record {} names the origin {name} axis, which does not lie along the direction; the direction pick stays native",
                record.record_index
            ),
        );
        return None;
    }
    Some(entity)
}

fn run(
    stored: &DesignRectangularPatternConstruction,
    axis: usize,
    record: Option<&DesignRectangularPatternDirection>,
    direction: Option<UnitVector3>,
    source: &mut Source<'_>,
) -> Option<LinearRun> {
    // Generated instances are found by the distance from the seed to the last one.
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
        stored.owner_record_indices[axis + 2],
    );
    let count = source
        .owner(stored.owner_record_indices[axis], &ValueKind::Integer)
        .filter(|parameter| parameter.value == Some(ParameterValue::Integer(i64::from(count))))
        .map_or(Dimension::Literal(count), |parameter| {
            Dimension::Parameter(parameter.id.clone())
        });
    let selection = match record {
        Some(record) => {
            let mut pick = source
                .read
                .pick(source.scope, record.selection_record_index);
            // Only a pick that names nothing and caches no geometry takes the axis.
            let native = pick.target == PickTarget::Native { within: None }
                && pick.witness.is_none()
                && pick.resolved.is_none();
            if let Some(entity) = native
                .then(|| origin_axis(record, direction, source))
                .flatten()
            {
                pick.target = PickTarget::Principal {
                    entity,
                    container: None,
                };
            }
            Some(source.selection(vec![pick], "a direction"))
        }
        None if active(stored)[axis] && direction.is_none() => Some(source.unread("a direction")),
        None if direction.is_none() => Some(super::selections::unread()),
        None => None,
    };
    let inputs = selection
        .map(|selection| input(selection, None))
        .into_iter()
        .collect();
    Some(LinearRun {
        direction: Construction::new(inputs, direction),
        run: PatternRun {
            spacing: if adjacent {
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
            sides: symmetric(stored, axis).map(|symmetric| {
                if symmetric {
                    RunSides::Symmetric {
                        count: Some(SymmetricMeasure::Total),
                        extent: (!adjacent).then_some(SymmetricMeasure::PerSide),
                    }
                } else {
                    RunSides::One
                }
            }),
            seed: None,
            increments: Vec::new(),
        },
    })
}

#[cfg(test)]
mod tests;
