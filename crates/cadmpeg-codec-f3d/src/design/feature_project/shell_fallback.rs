use crate::container::ContainerScan;
use crate::design::decode::scopes::shell_observation::{self, Frame, Readout, Slot};
#[cfg(test)]
use crate::design::decode::sketch::IndexedRecordOffsets;
use crate::design::face_resolve::resolved_historical_face_group;
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::{ShellJoin, ShellMode};
use cadmpeg_ir::features::selections::{BodySelection, FaceSelection};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{HashMap, HashSet};

pub(crate) struct Inputs<'a> {
    pub(crate) scan: &'a ContainerScan<'a>,
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) faces: &'a [DesignFaceOperand],
}

fn only<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn is_native(feature: &Feature) -> bool {
    matches!(feature.evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Native { kind, .. }) if kind.as_str() == "Shell")
}

pub(crate) fn project(features: &mut [Feature], inputs: &Inputs<'_>) -> Result<(), CodecError> {
    let candidates = features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| is_native(feature).then_some(index))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(());
    }
    let native_refs = candidates
        .iter()
        .filter_map(|index| features[*index].native_ref.as_deref())
        .collect::<HashSet<_>>();
    let scopes = inputs
        .scopes
        .iter()
        .filter(|scope| native_refs.contains(scope.id.as_str()))
        .collect::<Vec<_>>();
    let mut readouts: HashMap<String, Vec<Readout>> = HashMap::new();
    for entry in inputs.scan.entries.iter().filter(|entry| {
        inputs
            .scan
            .is_design_stream(entry, ContainerRole::Bulkstream)
    }) {
        let stream = crate::ids::native_scope(&entry.name);
        let selected = scopes
            .iter()
            .copied()
            .filter(|scope| native_stream(&scope.id) == Some(stream.as_str()))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            continue;
        }
        let bytes = inputs.scan.entry_bytes(&entry.name)?;
        let records = inputs.scan.design_record_offsets(&entry.name)?;
        for scope in selected {
            readouts
                .entry(scope.id.clone())
                .or_default()
                .push(shell_observation::read(inputs.ctx, bytes, &records, scope)?);
        }
    }
    let mut planned = Vec::new();
    for index in candidates {
        let mut feature = features[index].clone();
        project_one(&mut feature, inputs, &readouts)?;
        planned.push((index, feature));
    }
    for (index, feature) in planned {
        features[index] = feature;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Wall {
    Unknown,
    Absent,
    Present(Option<f64>),
}

fn wall(slot: Option<&Slot>, scope: &DesignParameterScope, readout: &Readout) -> Wall {
    match slot {
        None => Wall::Unknown,
        Some(Slot { record: None, .. }) => Wall::Absent,
        Some(Slot {
            record: Some(record),
            ..
        }) => {
            let scalar = only(readout.scalars.iter().filter(|scalar| {
                scalar.record == *record
                    && scalar.owner.is_none_or(|owner| owner == scope.record_index)
                    && scalar.value > 0.0
            }));
            Wall::Present(scalar.map(|scalar| scalar.value))
        }
    }
}

fn selected_frame<'a>(readout: &'a Readout, scope: &DesignParameterScope) -> Option<&'a Frame> {
    let aligned = readout
        .frames
        .iter()
        .filter(|frame| frame.aligned)
        .collect::<Vec<_>>();
    match aligned.as_slice() {
        [frame] => Some(frame),
        [] => {
            let bound = readout
                .frames
                .iter()
                .filter(|frame| {
                    frame.slots.iter().any(|slot| {
                        matches!(wall(slot.as_ref(), scope, readout), Wall::Present(Some(_)))
                    })
                })
                .collect::<Vec<_>>();
            match bound.as_slice() {
                [frame] => Some(frame),
                [] => only(readout.frames.iter().filter(|frame| {
                    frame
                        .slots
                        .iter()
                        .flatten()
                        .any(|slot| slot.record.is_some())
                })),
                _ => None,
            }
        }
        _ => None,
    }
}

fn project_one(
    feature: &mut Feature,
    inputs: &Inputs<'_>,
    readouts: &HashMap<String, Vec<Readout>>,
) -> Result<(), CodecError> {
    let scopes = inputs
        .scopes
        .iter()
        .filter(|scope| feature.native_ref.as_deref() == Some(scope.id.as_str()))
        .collect::<Vec<_>>();
    let scope = only(scopes.iter().copied())
        .filter(|scope| matches!(scope.payload(), DesignScopePayload::Shell(_)));
    let readout = scope
        .and_then(|scope| readouts.get(&scope.id))
        .and_then(|rows| only(rows.iter()));
    let complete = scope.and_then(|scope| match scope.payload() {
        DesignScopePayload::Shell(Some(operation)) => Some(operation),
        _ => None,
    });
    let frame = if complete.is_none() {
        readout
            .zip(scope)
            .and_then(|(readout, scope)| selected_frame(readout, scope))
    } else {
        None
    };
    let groups = inputs
        .groups
        .iter()
        .filter(|group| {
            scopes.iter().any(|scope| {
                group.scope_record_index == scope.record_index
                    && native_stream(&group.id) == native_stream(&scope.id)
            })
        })
        .collect::<Vec<_>>();
    let owners = inputs
        .owners
        .iter()
        .filter(|owner| {
            scopes.iter().any(|scope| {
                owner.scope_record_index() == scope.record_index
                    && native_stream(owner.id()) == native_stream(&scope.id)
            })
        })
        .collect::<Vec<_>>();
    let parameters = inputs
        .parameters
        .iter()
        .filter(|parameter| {
            owners.iter().any(|owner| {
                parameter.record_index == owner.parameter_record_index()
                    && native_stream(&parameter.id) == native_stream(owner.id())
            })
        })
        .collect::<Vec<_>>();
    let (walls, join) = if let Some(operation) = complete {
        let inside = Wall::Present(Some(operation.thickness.get()));
        let outside = operation
            .wall_slots
            .as_ref()
            .and_then(|slots| slots.outside.as_ref());
        let walls = match outside {
            Some(outside) => [inside, Wall::Present(Some(outside.thickness.get()))],
            None if operation.outward => [Wall::Absent, inside],
            None => [inside, Wall::Absent],
        };
        let join = operation.wall_slots.as_ref().map(|slots| {
            if slots.rounded_corners {
                ShellJoin::Arc
            } else {
                ShellJoin::Intersection
            }
        });
        (walls, join)
    } else if let (Some(scope), Some(readout), Some(frame)) = (scope, readout, frame) {
        let walls = std::array::from_fn(|index| wall(frame.slots[index].as_ref(), scope, readout));
        let join = frame.rounded.as_ref().map(|rounded| {
            if rounded.value == 1 {
                ShellJoin::Arc
            } else {
                ShellJoin::Intersection
            }
        });
        (walls, join)
    } else {
        ([Wall::Unknown; 2], None)
    };
    let (amount, outward, mode) = match walls {
        [Wall::Present(value), Wall::Absent] => (value, Some(false), None),
        [Wall::Absent, Wall::Present(value)] => (value, Some(true), None),
        [Wall::Present(inside), Wall::Present(outside)] => {
            let equal = inside
                .zip(outside)
                .filter(|(inside, outside)| inside.to_bits() == outside.to_bits());
            (
                equal.map(|(inside, outside)| inside + outside),
                None,
                Some(ShellMode::BothSides),
            )
        }
        _ => (None, None, None),
    };
    let amount = amount.or_else(|| {
        if complete.is_some() || frame.is_some() {
            return None;
        }
        let (scope, readout) = scope.zip(readout)?;
        let candidates = readout
            .frames
            .iter()
            .filter(|frame| {
                frame
                    .slots
                    .iter()
                    .flatten()
                    .any(|slot| slot.record.is_some())
            })
            .map(|frame| {
                match std::array::from_fn(|index| wall(frame.slots[index].as_ref(), scope, readout))
                {
                    [Wall::Present(Some(value)), Wall::Absent]
                    | [Wall::Absent, Wall::Present(Some(value))] => Some(value),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        let value = candidates.first().copied().flatten()?;
        candidates
            .iter()
            .all(|candidate| {
                candidate.is_some_and(|candidate| candidate.to_bits() == value.to_bits())
            })
            .then_some(value)
    });
    let thickness = amount.and_then(|value| {
        PositiveLength::new(value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE)
    });
    let eligible = |group: &&DesignConstructionOperandGroup| {
        scope.is_some_and(|scope| {
            group.scope_record_index == scope.record_index
                && native_stream(&group.id) == native_stream(&scope.id)
        }) && frame
            .and_then(|frame| frame.groups.as_ref())
            .is_none_or(|run| {
                run.entries
                    .iter()
                    .flatten()
                    .any(|entry| entry.value == group.record_index)
            })
    };
    let faces = only(
        groups
            .iter()
            .copied()
            .filter(|group| eligible(group) && group.role() == DesignOperandRole::ROLE_0X10),
    );
    let bodies = only(
        groups
            .iter()
            .copied()
            .filter(|group| eligible(group) && group.role() == DesignOperandRole::BODIES_A),
    );
    let removed_faces = match (scope, faces) {
        (Some(scope), Some(group)) => resolved_historical_face_group(
            scope,
            scope.previous_history_state_id(),
            group,
            inputs.faces,
        )
        .unwrap_or_else(|| FaceSelection::Native(group.id.clone())),
        _ => FaceSelection::Unresolved,
    };
    let readouts = feature.native_ref.as_ref().and_then(|id| readouts.get(id));
    let evidence = cadmpeg_core::serde_erase::to_json_string(&ShellEvidence {
        groups: &groups,
        native: feature.evaluation.definition(),
        owners: &owners,
        parameters: &parameters,
        readouts: &readouts,
        scopes: &scopes,
    })
    .map_err(CodecError::malformed)?;
    inputs.ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(evidence.len()),
        "retain F3D partial Shell source",
    )?;
    feature
        .source_properties
        .insert(cadmpeg_core::nonblank_literal!("shell:source"), evidence);
    feature
        .evaluation
        .set_definition(FeatureDefinition::Operation(FeatureOperation::Shell {
            bodies: bodies.map(|group| BodySelection::Native(group.id.clone())),
            removed_faces,
            thickness,
            outward,
            mode,
            join,
            resolve_intersections: None,
            allow_self_intersections: None,
        }));
    Ok(())
}

#[derive(serde::Serialize)]
struct ShellEvidence<'a, A, B, C, D, E, F> {
    groups: &'a A,
    native: &'a B,
    owners: &'a C,
    parameters: &'a D,
    readouts: &'a E,
    scopes: &'a F,
}

#[cfg(test)]
mod tests;
