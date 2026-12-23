// SPDX-License-Identifier: Apache-2.0
//! Curve-from-equation feature transfer and assignment parameter ordering.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId as IrFeatureId, ParameterId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{CoordinateFrame, Helix, HelixAxis, Operation};
use crate::decode::parameter::{Parameter, ParameterReading, ParameterSource};

use super::coverage::source_section;
use super::native::annotate;

pub(super) fn curve_expression_record_id(record: &crate::curve::CurveExpressionRecord) -> String {
    format!(
        "creo:depdb:curve_expression#{}-{}-{}",
        if record.backup { "backup" } else { "active" },
        record.entity_id,
        record.offset
    )
}

const EPS_HELIX_BASIS_LENGTH: f64 = 1.0e-12;
const EPS_HELIX_BASIS_ORIGIN: f64 = 1.0e-12;
const EPS_HELIX_UV_EQUAL: f64 = 1.0e-9;
const EPS_HELIX_UV_ORTHO: f64 = 1.0e-9;

#[derive(Debug)]
struct CurveExpressionParameterOrder {
    ordinals: Vec<u32>,
    cyclic_edges: HashSet<(usize, usize)>,
}

/// The frame a curve relation's coordinates are in: its x axis, y axis, z axis
/// and origin.
fn curve_expression_frame(
    record: &crate::curve::CurveExpressionRecord,
) -> Option<([Vector3; 3], Point3)> {
    let slots = record.local_system.as_ref()?.explicit_slots?.get();
    let u = Vector3::new(slots[0], slots[1], slots[2]);
    let v = Vector3::new(slots[6], slots[7], slots[8]);
    let u_norm = u.norm();
    let v_norm = v.norm();
    let scale = u_norm.max(v_norm).max(1.0);
    if !u_norm.is_finite()
        || !v_norm.is_finite()
        || u_norm <= EPS_HELIX_BASIS_LENGTH
        || v_norm <= EPS_HELIX_BASIS_LENGTH
        || (u_norm - v_norm).abs() > EPS_HELIX_UV_EQUAL * scale
        || (u.x * v.x + u.y * v.y + u.z * v.z).abs() > EPS_HELIX_UV_ORTHO * u_norm * v_norm
        || slots[3..6]
            .iter()
            .any(|value| value.abs() > EPS_HELIX_BASIS_ORIGIN)
    {
        return None;
    }
    let u = Vector3::new(u.x / u_norm, u.y / u_norm, u.z / u_norm);
    let v = Vector3::new(v.x / v_norm, v.y / v_norm, v.z / v_norm);
    let axis = Vector3::new(
        u.y * v.z - u.z * v.y,
        u.z * v.x - u.x * v.z,
        u.x * v.y - u.y * v.x,
    );
    Some(([u, v, axis], Point3::new(slots[9], slots[10], slots[11])))
}

fn curve_expression_helix_definition(
    ([u, v, axis], origin): ([Vector3; 3], Point3),
    helix: &crate::curve::CurveExpressionHelix,
) -> Option<ProceduralCurveDefinition> {
    let (sin, cos) = helix.start_angle.get().sin_cos();
    let major_direction = Vector3::new(
        u.x * cos + v.x * sin,
        u.y * cos + v.y * sin,
        u.z * cos + v.z * sin,
    );
    let tangent_direction = Vector3::new(
        -u.x * sin + v.x * cos,
        -u.y * sin + v.y * cos,
        -u.z * sin + v.z * cos,
    );
    let minor_direction = if helix.clockwise {
        Vector3::new(
            -tangent_direction.x,
            -tangent_direction.y,
            -tangent_direction.z,
        )
    } else {
        tangent_direction
    };
    Some(ProceduralCurveDefinition::Helix(
        cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
            [0.0, helix.revolutions.get() * std::f64::consts::TAU],
            cadmpeg_ir::geometry::helix::HelixFrame {
                center: Point3::new(
                    origin.x + axis.x * helix.z_start.get(),
                    origin.y + axis.y * helix.z_start.get(),
                    origin.z + axis.z * helix.z_start.get(),
                ),
                major: Vector3::new(
                    major_direction.x * helix.radius.get(),
                    major_direction.y * helix.radius.get(),
                    major_direction.z * helix.radius.get(),
                ),
                minor: Vector3::new(
                    minor_direction.x * helix.radius.get(),
                    minor_direction.y * helix.radius.get(),
                    minor_direction.z * helix.radius.get(),
                ),
                pitch: Vector3::new(
                    axis.x * helix.height.get() / helix.revolutions.get(),
                    axis.y * helix.height.get() / helix.revolutions.get(),
                    axis.z * helix.height.get() / helix.revolutions.get(),
                ),
                axis,
            },
            0.0,
            None,
        )
        .ok()?,
    ))
}

fn curve_expression_helix_operation(
    reference: Vector3,
    helix: &crate::curve::CurveExpressionHelix,
    procedural: &ProceduralCurveDefinition,
) -> Option<Operation> {
    let ProceduralCurveDefinition::Helix(helix_payload) = procedural else {
        return None;
    };
    let pitch = helix_payload.pitch();
    let axis = helix_payload.axis();

    let axial_pitch = pitch.x * axis.x + pitch.y * axis.y + pitch.z * axis.z;
    Some(Operation::Helix(Helix {
        axis: HelixAxis::Placed {
            origin: *helix_payload.center(),
            direction: cadmpeg_ir::units::NonzeroVector3::new(axis.get())?,
            reference: cadmpeg_ir::units::NonzeroVector3::new(reference)?,
            radius: helix.radius,
            pitch: cadmpeg_ir::scalar::NonZeroLength::new(axial_pitch)?,
        },
        revolutions: helix.revolutions,
        start_angle: helix.start_angle,
        clockwise: helix.clockwise,
    }))
}

/// The strongly connected component of each assignment.
fn expression_dependency_components(
    ctx: &DecodeContext<'_>,
    dependencies: &[Vec<usize>],
) -> Result<Vec<usize>, CodecError> {
    const OPERATION: &str = "creo curve-expression dependency components";
    let count = dependencies.len();
    // Discovery ordinals start at one; zero marks an unvisited assignment.
    let mut discovered = ctx.alloc_filled(count, 0usize, OPERATION)?;
    let mut lowest = ctx.alloc_filled(count, 0usize, OPERATION)?;
    let mut components = ctx.alloc_filled(count, None, OPERATION)?;
    let mut next_ordinal = 1usize;
    let mut next_component = 0usize;
    let mut open = Vec::new();
    let mut path = Vec::new();
    for start in 0..count {
        if discovered[start] != 0 {
            continue;
        }
        path.push((start, 0usize));
        while let Some((index, next)) = path.last_mut() {
            let index = *index;
            if *next == 0 {
                discovered[index] = next_ordinal;
                lowest[index] = next_ordinal;
                next_ordinal += 1;
                open.push(index);
            }
            if let Some(&dependency) = dependencies[index].get(*next) {
                *next += 1;
                if discovered[dependency] == 0 {
                    path.push((dependency, 0));
                } else if components[dependency].is_none() {
                    lowest[index] = lowest[index].min(discovered[dependency]);
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                lowest[parent] = lowest[parent].min(lowest[index]);
            }
            if lowest[index] == discovered[index] {
                while let Some(member) = open.pop() {
                    components[member] = Some(next_component);
                    if member == index {
                        break;
                    }
                }
                next_component += 1;
            }
        }
    }
    Ok(components.into_iter().flatten().collect())
}

fn curve_expression_parameter_order(
    ctx: &DecodeContext<'_>,
    record: &crate::curve::CurveExpressionRecord,
    unique_assignment_indices: &BTreeMap<String, usize>,
) -> Result<Option<CurveExpressionParameterOrder>, CodecError> {
    let mut dependencies = ctx.alloc_filled(
        record.assignments.len(),
        Vec::new(),
        "creo curve-expression dependency rows",
    )?;
    for (row, assignment) in dependencies.iter_mut().zip(&record.assignments) {
        let mut seen = HashSet::new();
        for name in &assignment.dependencies {
            let mut key = name.clone();
            key.make_ascii_lowercase();
            let Some(&index) = unique_assignment_indices.get(&key) else {
                continue;
            };
            if seen.insert(index) {
                row.push(index);
            }
        }
    }
    let components = expression_dependency_components(ctx, &dependencies)?;
    let mut cyclic_edges = HashSet::new();
    let mut consumers = ctx.alloc_filled(
        dependencies.len(),
        Vec::new(),
        "creo curve-expression consumer rows",
    )?;
    let mut unassigned = ctx.alloc_filled(
        dependencies.len(),
        0usize,
        "creo curve-expression unassigned dependencies",
    )?;
    for (consumer, dependency_indices) in dependencies.iter().enumerate() {
        for &dependency in dependency_indices {
            if components[dependency] == components[consumer] {
                cyclic_edges.insert((consumer, dependency));
            } else {
                consumers[dependency].push(consumer);
                unassigned[consumer] += 1;
            }
        }
    }
    let mut ordinals = ctx.alloc_filled(
        dependencies.len(),
        0u32,
        "creo curve-expression parameter ordinals",
    )?;
    let mut ready = BinaryHeap::new();
    ready.extend(
        (0..dependencies.len())
            .filter(|&index| unassigned[index] == 0)
            .map(Reverse),
    );
    for ordinal in 0..dependencies.len() {
        let Some(Reverse(index)) = ready.pop() else {
            return Ok(None);
        };
        let Ok(ordinal) = u32::try_from(ordinal) else {
            return Ok(None);
        };
        ordinals[index] = ordinal;
        for &consumer in &consumers[index] {
            unassigned[consumer] -= 1;
            if unassigned[consumer] == 0 {
                ready.push(Reverse(consumer));
            }
        }
    }
    Ok(Some(CurveExpressionParameterOrder {
        ordinals,
        cyclic_edges,
    }))
}

fn curve_expression_parameter_names(
    assignments: &[crate::curve::CurveExpressionAssignment],
) -> Result<Vec<Option<String>>, CodecError> {
    let mut counts = BTreeMap::new();
    for assignment in assignments {
        if let Some((name, _)) = assignment.parameter_target() {
            let mut key = name.to_owned();
            key.make_ascii_lowercase();
            match counts.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(1usize);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    *entry.get_mut() += 1;
                }
            }
        }
    }
    let mut occurrences = BTreeMap::new();
    let mut names = Vec::new();
    for assignment in assignments {
        let name = if let Some((name, _)) = assignment.parameter_target() {
            let mut key = name.to_owned();
            key.make_ascii_lowercase();
            if counts[&key] == 1 {
                Some(name.to_owned())
            } else {
                let occurrence = match occurrences.entry(key) {
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(0usize),
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                };
                *occurrence += 1;
                let mut output = name.to_owned();
                let mut digits = [0u8; 20];
                let mut value = *occurrence;
                let mut width = 0;
                loop {
                    digits[width] = u8::try_from(value % 10).map_err(|_| {
                        cadmpeg_core::CodecError::malformed(
                            "Creo occurrence decimal digit exceeds u8",
                        )
                    })?;
                    width += 1;
                    value /= 10;
                    if value == 0 {
                        break;
                    }
                }
                output.push('#');
                for &digit in digits[..width].iter().rev() {
                    output.push(char::from(b'0' + digit));
                }
                Some(output)
            }
        } else {
            None
        };
        names.push(name);
    }
    Ok(names)
}

#[derive(Debug)]
struct AssignmentIndices {
    by_name: BTreeMap<String, Option<usize>>,
    unique: BTreeMap<String, usize>,
}

fn curve_expression_assignment_indices(
    record: &crate::curve::CurveExpressionRecord,
) -> AssignmentIndices {
    let mut by_name = BTreeMap::<String, Option<usize>>::new();
    for (ordinal, assignment) in record.assignments.iter().enumerate() {
        if assignment.activation == crate::curve::CurveExpressionActivation::Inactive {
            continue;
        }
        let Some((name, _)) = assignment.parameter_target() else {
            continue;
        };
        let mut key = name.to_owned();
        key.make_ascii_lowercase();
        match by_name.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Some(ordinal));
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                *entry.get_mut() = None;
            }
        }
    }
    let mut unique = BTreeMap::new();
    for (name, index) in &by_name {
        if let Some(index) = index {
            let key = name.to_owned();
            unique.insert(key, *index);
        }
    }
    AssignmentIndices { by_name, unique }
}

fn curve_expression_emitted_ordinals(
    record: &crate::curve::CurveExpressionRecord,
    parameter_ordinals: &[u32],
) -> Result<BTreeMap<usize, u32>, CodecError> {
    let mut indices = Vec::new();
    for (index, assignment) in record.assignments.iter().enumerate() {
        if assignment.parameter_target().is_some() {
            indices.push(index);
        }
    }
    indices
        .as_mut_slice()
        .sort_by(|left, right| parameter_ordinals[*left].cmp(&parameter_ordinals[*right]));
    let mut emitted = BTreeMap::new();
    for (ordinal, index) in indices.into_iter().enumerate() {
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("curve expression parameter ordinal exceeds u32"))?;
        emitted.insert(index, ordinal);
    }
    Ok(emitted)
}

/// The names an assignment reads whose assignment closes a cycle.
fn curve_expression_cyclic_names(
    assignment: &crate::curve::CurveExpressionAssignment,
    assignment_ordinal: usize,
    indices: &AssignmentIndices,
    cyclic_edges: &HashSet<(usize, usize)>,
) -> Vec<String> {
    let mut cyclic = assignment
        .dependencies
        .iter()
        .filter(|name| {
            indices
                .unique
                .get(&name.to_ascii_lowercase())
                .is_some_and(|dependency| cyclic_edges.contains(&(assignment_ordinal, *dependency)))
        })
        .cloned()
        .collect::<Vec<_>>();
    cyclic.sort_unstable();
    cyclic.dedup();
    cyclic
}

fn curve_expression_parameter_dependencies(
    record: &crate::curve::CurveExpressionRecord,
    assignment_ordinal: usize,
    assignment_indices_by_name: &BTreeMap<String, Option<usize>>,
    unique_assignment_indices: &BTreeMap<String, usize>,
    cyclic_edges: &HashSet<(usize, usize)>,
    dimension_parameters: &BTreeMap<String, ParameterId>,
) -> Result<Vec<ParameterId>, CodecError> {
    let assignment = &record.assignments[assignment_ordinal];
    let mut seen = BTreeSet::new();
    let mut dependencies = Vec::new();
    let mut dimension_dependencies = Vec::new();
    for name in &assignment.dependencies {
        let mut key = name.clone();
        key.make_ascii_lowercase();
        if let Some(&dependency) = unique_assignment_indices.get(&key) {
            if cyclic_edges.contains(&(assignment_ordinal, dependency))
                || seen.contains(&dependency)
            {
                continue;
            }
            seen.insert(dependency);
            dependencies.push(crate::identity::compose_checked::<ParameterId>(
                &crate::identity::DEPDB_CURVE_EXPRESSION_PARAMETER,
                format_args!("{}-{}-{dependency}", record.entity_id, record.offset),
            )?);
        }
        if assignment_indices_by_name.contains_key(&key) {
            continue;
        }
        let Some(parameter) = dimension_parameters.get(&key) else {
            continue;
        };
        if dependencies.contains(parameter) || dimension_dependencies.contains(&parameter) {
            continue;
        }
        dimension_dependencies.push(parameter);
    }
    for parameter in dimension_dependencies {
        let copied = parameter.as_str().to_owned();
        let copied = ParameterId::try_from(copied).map_err(|_| {
            CodecError::malformed("curve expression dimension parameter id is invalid")
        })?;
        dependencies.push(copied);
    }
    Ok(dependencies)
}

pub(super) fn transfer_curve_expression_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    dimension_parameters: &BTreeMap<String, ParameterId>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let mut transferred_parameter_count = 0;
    for record in scan
        .curves
        .expressions
        .iter()
        .filter(|record| !record.backup)
    {
        let source_section = source_section(scan, record.offset);
        let feature_id = crate::identity::compose_checked::<IrFeatureId>(
            &crate::identity::DEPDB_CURVE_EXPRESSION_FEATURE,
            format_args!("{}-{}", record.entity_id, record.offset),
        )?;
        let indices = curve_expression_assignment_indices(record);
        let Some(CurveExpressionParameterOrder {
            ordinals: parameter_ordinals,
            cyclic_edges,
        }) = curve_expression_parameter_order(ctx, record, &indices.unique)?
        else {
            continue;
        };
        let parameter_names = curve_expression_parameter_names(&record.assignments)?;
        let emitted_ordinals = curve_expression_emitted_ordinals(record, &parameter_ordinals)?;
        for (assignment_ordinal, assignment) in record.assignments.iter().enumerate() {
            let Some((_assignment_name, _declared_unit)) = assignment.parameter_target() else {
                continue;
            };
            let Some(&ordinal) = emitted_ordinals.get(&assignment_ordinal) else {
                continue;
            };
            let Some(parameter_name) = parameter_names
                .get(assignment_ordinal)
                .and_then(Option::as_ref)
            else {
                return Err(cadmpeg_core::CodecError::malformed(format!(
                    "curve expression record {} assignment {} has no parameter name",
                    record.entity_id, assignment_ordinal
                )));
            };
            let parameter_id = crate::identity::compose_checked::<ParameterId>(
                &crate::identity::DEPDB_CURVE_EXPRESSION_PARAMETER,
                format_args!(
                    "{}-{}-{assignment_ordinal}",
                    record.entity_id, record.offset
                ),
            )?;
            let dependencies = curve_expression_parameter_dependencies(
                record,
                assignment_ordinal,
                &indices.by_name,
                &indices.unique,
                &cyclic_edges,
                dimension_parameters,
            )?;
            annotate(
                annotations,
                &parameter_id,
                &source_section,
                cadmpeg_core::decode::u64_from_index(assignment.offset),
                "curve_expression_assignment",
                Exactness::Derived,
            )?;
            ctx.charge_entities(1, "admit Creo model parameters")?;
            let reading = match &assignment.value {
                Some(crate::curve::CurveExpressionValue::Number(value)) => {
                    Some(ParameterReading::Real(*value))
                }
                Some(crate::curve::CurveExpressionValue::Length(value)) => {
                    Length::new(value.get()).map(ParameterReading::Length)
                }
                Some(crate::curve::CurveExpressionValue::Angle(value)) => {
                    cadmpeg_ir::scalar::Angle::new(value.get().to_radians())
                        .map(ParameterReading::Angle)
                }
                Some(crate::curve::CurveExpressionValue::Quantity(value)) => {
                    Some(ParameterReading::Quantity(*value))
                }
                Some(crate::curve::CurveExpressionValue::String(value)) => {
                    Some(ParameterReading::Text(value.clone()))
                }
                None => None,
            };
            let cyclic = curve_expression_cyclic_names(
                assignment,
                assignment_ordinal,
                &indices,
                &cyclic_edges,
            );
            source_carriers.admit_parameter(Parameter {
                id: crate::identity::copy_checked_id(parameter_id.as_str())?,
                owner: crate::identity::copy_checked_id(feature_id.as_str())?,
                ordinal,
                name: parameter_name.to_owned(),
                reading,
                source: ParameterSource::Assignment {
                    assignment: assignment.clone(),
                    cyclic,
                },
                dependencies,
                native_ref: curve_expression_record_id(record),
            })?;
            transferred_parameter_count += 1;
        }
        let helix = crate::curve::expression_helix(ctx, record)?;
        let frame = curve_expression_frame(record);
        let placed_helix = helix
            .as_ref()
            .zip(frame)
            .and_then(|(helix, frame)| curve_expression_helix_definition(frame, helix));
        let neutral_helix = helix
            .as_ref()
            .zip(frame)
            .zip(placed_helix.as_ref())
            .and_then(|((helix, ([reference, ..], _)), procedural)| {
                curve_expression_helix_operation(reference, helix, procedural)
            });
        if let Some(procedural_definition) = placed_helix {
            let curve_id = crate::identity::compose_checked::<CurveId>(
                &crate::identity::DEPDB_CURVE_EXPRESSION_CURVE,
                format_args!("{}-{}", record.entity_id, record.offset),
            )?;
            let procedural_id = crate::identity::compose_checked::<ProceduralCurveId>(
                &crate::identity::DEPDB_CURVE_EXPRESSION_HELIX,
                format_args!("{}-{}", record.entity_id, record.offset),
            )?;
            annotate(
                annotations,
                &curve_id,
                &source_section,
                cadmpeg_core::decode::u64_from_index(record.offset),
                "curve_expression_carrier",
                Exactness::Unknown,
            )?;
            annotate(
                annotations,
                &procedural_id,
                &source_section,
                cadmpeg_core::decode::u64_from_index(record.offset),
                "curve_expression_helix",
                Exactness::Derived,
            )?;
            ctx.charge_entities(1, "admit Creo model curves")?;
            source_carriers.admit_curve(
                ctx,
                ir,
                Curve {
                    parameter_range: None,
                    id: crate::identity::copy_checked_id(curve_id.as_str())?,
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                    source_object: None,
                },
            )?;
            source_carriers.admit_procedural_curve(
                ir,
                &curve_id,
                ProceduralCurve::new(procedural_id, procedural_definition),
            )?;
        }
        let axis_operation = if let Some(operation) = neutral_helix {
            Some(operation)
        } else if let Some(helix) = helix {
            (|| {
                Some(Operation::Helix(Helix {
                    axis: HelixAxis::Native {
                        radius: helix.radius,
                        rise: Length::new(helix.height.get())?,
                    },
                    revolutions: helix.revolutions,
                    start_angle: helix.start_angle,
                    clockwise: helix.clockwise,
                }))
            })()
        } else {
            None
        };
        let operation = axis_operation.unwrap_or(Operation::CurveEquation {
            frame: frame.and_then(|([x_axis, y_axis, z_axis], origin)| {
                CoordinateFrame::new(origin, x_axis, y_axis, z_axis)
            }),
        });
        annotate(
            annotations,
            &feature_id,
            &source_section,
            cadmpeg_core::decode::u64_from_index(record.expression_offset),
            "curve_expression_feature",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model features")?;
        source_carriers.admit_feature(FeatureRecord {
            native_ref: Some(curve_expression_record_id(record)),
            ..FeatureRecord::new(feature_id, operation)
        })?;
    }
    Ok(transferred_parameter_count)
}

#[cfg(test)]
mod tests;
