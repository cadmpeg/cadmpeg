// SPDX-License-Identifier: Apache-2.0
//! Constructive-solid primitive validation and native semantic ownership.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::geometry::{
    declared_orthogonal_vectors, declared_unit_vector, entry_transform, ProjectionOutcome,
};
use super::pointer;

use crate::directory::{negated_sequence, DirectoryEntry, UseFlag};
use crate::global::ProjectedGlobal;
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;
use crate::profile::{boolean_operand_type, primitive_solid_type};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::CadIr;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrimitiveSolidKind {
    Block,
    RightAngularWedge,
    RightCircularCylinder,
    RightCircularConeFrustum,
    Sphere,
    Torus,
    Ellipsoid,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PrimitiveLayout {
    pub(crate) kind: PrimitiveSolidKind,
    pub(crate) dimension_names: &'static [&'static str],
    pub(crate) origin_start: usize,
    pub(crate) x_axis_start: Option<usize>,
    pub(crate) z_axis_start: Option<usize>,
    pub(crate) last_dimension_default: Option<f64>,
}

pub(crate) const fn primitive_layout(entity_type: i64) -> Option<PrimitiveLayout> {
    use PrimitiveSolidKind as K;
    const fn row(
        kind: PrimitiveSolidKind,
        dimension_names: &'static [&'static str],
        origin_start: usize,
        x_axis_start: Option<usize>,
        z_axis_start: Option<usize>,
        last_dimension_default: Option<f64>,
    ) -> PrimitiveLayout {
        PrimitiveLayout {
            kind,
            dimension_names,
            origin_start,
            x_axis_start,
            z_axis_start,
            last_dimension_default,
        }
    }
    Some(match entity_type {
        150 => row(
            K::Block,
            &["x_length", "y_length", "z_length"],
            4,
            Some(7),
            Some(10),
            None,
        ),
        152 => row(
            K::RightAngularWedge,
            &["x_length", "y_length", "z_length", "top_x_length"],
            5,
            Some(8),
            Some(11),
            None,
        ),
        154 => row(
            K::RightCircularCylinder,
            &["height", "radius"],
            3,
            None,
            Some(6),
            None,
        ),
        156 => row(
            K::RightCircularConeFrustum,
            &["height", "large_radius", "small_radius"],
            4,
            None,
            Some(7),
            Some(0.0),
        ),
        158 => row(K::Sphere, &["radius"], 2, None, None, None),
        160 => row(
            K::Torus,
            &["major_radius", "minor_radius"],
            3,
            None,
            Some(6),
            None,
        ),
        168 => row(
            K::Ellipsoid,
            &["x_radius", "y_radius", "z_radius"],
            4,
            Some(7),
            Some(10),
            None,
        ),
        _ => return None,
    })
}

fn vector_or(record: &ParameterRecord, start: usize, default: Vector3) -> Option<Vector3> {
    Some(Vector3::new(
        record.number_or(start, default.x)?,
        record.number_or(start.checked_add(1_usize)?, default.y)?,
        record.number_or(start.checked_add(2_usize)?, default.z)?,
    ))
}

struct ProfileIndex<'a> {
    curves: BTreeSet<&'a str>,
    edges_by_curve: BTreeMap<&'a str, Vec<&'a cadmpeg_ir::topology::Edge>>,
    vertices: BTreeMap<&'a str, &'a str>,
    points: BTreeMap<&'a str, cadmpeg_ir::math::Point3>,
}

impl<'a> ProfileIndex<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let curves = ir
            .geometry
            .curves
            .iter()
            .map(|curve| curve.id.as_str())
            .collect();
        let mut edges_by_curve: BTreeMap<&'a str, Vec<&'a cadmpeg_ir::topology::Edge>> =
            BTreeMap::new();
        for edge in &ir.geometry.edges {
            if let Some(curve) = edge.curve() {
                edges_by_curve.entry(curve.as_str()).or_default().push(edge);
            }
        }
        let vertices = ir
            .geometry
            .vertices
            .iter()
            .map(|vertex| (vertex.id.as_str(), vertex.point.as_str()))
            .collect();
        let points = ir
            .geometry
            .points
            .iter()
            .map(|point| (point.id.as_str(), point.position().get()))
            .collect();
        Self {
            curves,
            edges_by_curve,
            vertices,
            points,
        }
    }

    fn closed(&self, curve: &str, tolerance: f64) -> Option<bool> {
        let point = |vertex: &cadmpeg_ir::ids::VertexId| {
            let point_id = self.vertices.get(vertex.as_str())?;
            self.points.get(point_id).copied()
        };
        let mut result = None;
        for edge in self.edges_by_curve.get(curve)? {
            let closed = match &edge.ends {
                Some(ends) => super::geometry::points_coincide(
                    point(&ends.start)?,
                    point(&ends.end)?,
                    tolerance,
                ),
                None => true,
            };
            if result.is_some_and(|previous| previous != closed) {
                return None;
            }
            result = Some(closed);
        }
        result
    }
}

#[derive(Clone, Copy)]
enum BooleanTerm {
    Operand(u32),
    Operation,
}

fn boolean_tree_is_valid(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    boolean_definitions: &BTreeMap<u32, Vec<BooleanTerm>>,
    path: &mut BTreeSet<u32>,
    memo: &mut BTreeMap<u32, bool>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let _depth = ctx.enter_nested("iges boolean tree validation")?;
    if let Some(valid) = memo.get(&sequence) {
        return Ok(*valid);
    }
    if !path.insert(sequence) {
        return Ok(false);
    }
    let Some(entry) = entries.get(sequence) else {
        path.remove(&sequence);
        return Ok(false);
    };
    let Some(terms) = boolean_definitions.get(&sequence) else {
        path.remove(&sequence);
        return Ok(false);
    };
    let has_direct_brep = terms.iter().any(|term| {
        matches!(
            term,
            BooleanTerm::Operand(target)
                if entries
                    .get(*target)
                    .is_some_and(|target| target.entity_type == 186)
        )
    });
    let mut operands_valid = true;
    for term in terms {
        let valid = match term {
            BooleanTerm::Operation => true,
            BooleanTerm::Operand(target_sequence) => match entries.get(*target_sequence) {
                Some(target) if target.entity_type == 180 => boolean_tree_is_valid(
                    *target_sequence,
                    entries,
                    boolean_definitions,
                    path,
                    memo,
                    ctx,
                )?,
                Some(target) => boolean_operand_type(entry.form, target.entity_type),
                None => false,
            },
        };
        if !valid {
            operands_valid = false;
            break;
        }
    }
    let valid = operands_valid && has_direct_brep == (entry.form == 1);
    path.remove(&sequence);
    memo.insert(sequence, valid);
    Ok(valid)
}

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<ProjectionOutcome, CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut operands = BTreeSet::new();
    let mut losses = Vec::new();

    for entry in directory
        .iter()
        .filter(|entry| primitive_solid_type(entry.entity_type) && entry.form == 0)
    {
        let Some(record) = super::require_retained_geometry_record(&records, entry, &mut losses)
        else {
            continue;
        };
        if let Err(error) = entry_transform(entry, &entries, &records, global.matrix_context(), ctx)
        {
            error.non_resource()?;
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive placement is invalid"),
            );
            continue;
        }
        let Some(layout) = primitive_layout(entry.entity_type) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive solid type is unsupported"),
            );
            continue;
        };
        let dimension_count = layout.dimension_names.len();
        let mut dimensions = [0.0; 4];
        let mut dimensions_present = true;
        for (index, dimension) in dimensions.iter_mut().enumerate().take(dimension_count) {
            let Some(field) = index.checked_add(1_usize) else {
                dimensions_present = false;
                break;
            };
            let value = match layout.last_dimension_default {
                Some(default) if field == dimension_count => record.number_or(field, default),
                _ => record.number(field),
            };
            if let Some(value) = value {
                *dimension = value;
            } else {
                dimensions_present = false;
                break;
            }
        }
        if !dimensions_present {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive dimensions are not numeric"),
            );
            continue;
        }
        let dimensions = &dimensions[..dimension_count];
        let dimensions_valid = match entry.entity_type {
            150 => dimensions
                .iter()
                .all(|value| value.is_finite() && *value > 0.0),
            152 => {
                dimensions[..3]
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
                    && dimensions[3].is_finite()
                    && dimensions[3] >= 0.0
                    && dimensions[3] < dimensions[0]
            }
            154 | 158 => dimensions
                .iter()
                .all(|value| value.is_finite() && *value > 0.0),
            156 => {
                dimensions[0] > 0.0
                    && dimensions[1] > dimensions[2]
                    && dimensions[2] >= 0.0
                    && dimensions.iter().all(|value| value.is_finite())
            }
            160 => {
                dimensions[0] > dimensions[1]
                    && dimensions[1] > 0.0
                    && dimensions.iter().all(|value| value.is_finite())
            }
            168 => {
                dimensions[0] >= dimensions[1]
                    && dimensions[1] >= dimensions[2]
                    && dimensions[2] > 0.0
                    && dimensions.iter().all(|value| value.is_finite())
            }
            _ => false,
        };
        if !dimensions_valid {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive dimension invariant is violated"),
            );
            continue;
        }
        let PrimitiveLayout {
            origin_start,
            x_axis_start,
            z_axis_start,
            ..
        } = layout;
        let Some(origin) = vector_or(record, origin_start, Vector3::new(0.0, 0.0, 0.0)) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive origin is invalid"),
            );
            continue;
        };
        if !origin.is_finite() {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive origin is non-finite"),
            );
            continue;
        }
        let x_axis =
            x_axis_start.and_then(|start| vector_or(record, start, Vector3::new(1.0, 0.0, 0.0)));
        let z_axis =
            z_axis_start.and_then(|start| vector_or(record, start, Vector3::new(0.0, 0.0, 1.0)));
        let precision = global.real_precision();
        if x_axis_start.is_some() != x_axis.is_some()
            || z_axis_start.is_some() != z_axis.is_some()
            || x_axis_start.zip(x_axis).is_some_and(|(start, axis)| {
                declared_unit_vector(record, start, axis, precision).is_none()
            })
            || z_axis_start.zip(z_axis).is_some_and(|(start, axis)| {
                declared_unit_vector(record, start, axis, precision).is_none()
            })
            || x_axis_start
                .zip(x_axis)
                .zip(z_axis_start.zip(z_axis))
                .is_some_and(|((x_start, x_axis), (z_start, z_axis))| {
                    !declared_orthogonal_vectors(
                        record, x_start, x_axis, z_start, z_axis, precision,
                    )
                })
        {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("primitive axes are not orthonormal"),
            );
            continue;
        }
        decoded.insert(entry.sequence);
    }

    let mut profile_index = None;
    for entry in directory.iter().filter(|entry| {
        (entry.entity_type == 162 && matches!(entry.form, 0 | 1))
            || (entry.entity_type == 164 && entry.form == 0)
    }) {
        let Some(record) = super::require_retained_geometry_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let Some(profile) = pointer(record, 1) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid profile curve pointer is invalid"),
            );
            continue;
        };
        let index = profile_index.get_or_insert_with(|| ProfileIndex::new(ir));
        let mut profile_storage = [0_u8; 64];
        let profile_id =
            crate::ids::directory_lookup_key("iges:model:curve#D", profile, &mut profile_storage);
        if !profile_id.is_some_and(|id| index.curves.contains(id)) {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid profile curve pointer is invalid"),
            );
            continue;
        }
        let raw_amount = if entry.entity_type == 162 {
            record.number_or(2, 1.0)
        } else {
            record.number(2)
        };
        let Some(amount) = raw_amount.filter(|value| value.is_finite() && *value > 0.0) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid sweep amount is invalid"),
            );
            continue;
        };
        if entry.entity_type == 162 && amount > 1.0 {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid revolution fraction is greater than one"),
            );
            continue;
        }
        let (origin, direction_start) = if entry.entity_type == 162 {
            (vector_or(record, 3, Vector3::new(0.0, 0.0, 0.0)), 6)
        } else {
            (Some(Vector3::new(0.0, 0.0, 0.0)), 3)
        };
        let direction = vector_or(record, direction_start, Vector3::new(0.0, 0.0, 1.0));
        if origin.is_none_or(|origin| !origin.is_finite())
            || direction.is_none_or(|direction| {
                declared_unit_vector(record, direction_start, direction, global.real_precision())
                    .is_none()
            })
        {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid sweep axis is invalid"),
            );
            continue;
        }
        let Some(closed) =
            profile_id.and_then(|id| index.closed(id, global.minimum_resolution_mm()))
        else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid profile endpoints are unavailable"),
            );
            continue;
        };
        if (entry.entity_type == 162 && entry.form == 0 && closed)
            || (entry.entity_type == 164 && !closed)
        {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid sweep form disagrees with profile closure"),
            );
            continue;
        }
        if let Err(error) = entry_transform(entry, &entries, &records, global.matrix_context(), ctx)
        {
            error.non_resource()?;
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("solid sweep placement is invalid"),
            );
            continue;
        }
        decoded.insert(entry.sequence);
    }

    let mut boolean_definitions = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 180 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_retained_geometry_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let Some(count) = record.count(1).filter(|count| *count > 2) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Boolean postfix length is not greater than two"),
            );
            continue;
        };
        let mut terms = Vec::new();
        let mut terms_valid = true;
        for index in 0..count {
            let term = (|| {
                let value = record.integer(index.checked_add(2_usize)?)?;
                if value < 0 {
                    negated_sequence(value).map(BooleanTerm::Operand)
                } else if matches!(value, 1..=3) {
                    Some(BooleanTerm::Operation)
                } else {
                    None
                }
            })();
            if let Some(term) = term {
                terms.push(term);
            } else {
                terms_valid = false;
                break;
            }
        }
        if !terms_valid {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Boolean postfix term is invalid"),
            );
            continue;
        }
        let mut depth = 0_usize;
        let valid_stack = terms.iter().all(|term| match term {
            BooleanTerm::Operand(_) => {
                let Some(next) = depth.checked_add(1_usize) else {
                    return false;
                };
                depth = next;
                true
            }
            BooleanTerm::Operation if depth >= 2 => {
                let Some(next) = depth.checked_sub(1_usize) else {
                    return false;
                };
                depth = next;
                true
            }
            BooleanTerm::Operation => false,
        });
        if !valid_stack || depth != 1 {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Boolean postfix stack is unbalanced"),
            );
            continue;
        }
        boolean_definitions.insert(entry.sequence, terms);
    }
    let named_by_boolean = boolean_definitions.iter().map(|(&sequence, terms)| {
        let named = terms.iter().filter_map(|term| match term {
            BooleanTerm::Operand(target) => Some(*target),
            BooleanTerm::Operation => None,
        });
        (sequence, named)
    });
    let cyclic: BTreeSet<u32> = keyed_cycles(named_by_boolean).unordered().collect();
    let mut boolean_validity = BTreeMap::new();
    for sequence in boolean_definitions.keys() {
        let Some(entry) = entries.get(*sequence).copied() else {
            continue;
        };
        let operands_valid = boolean_tree_is_valid(
            *sequence,
            &entries,
            &boolean_definitions,
            &mut BTreeSet::new(),
            &mut boolean_validity,
            ctx,
        )?;
        if !operands_valid || cyclic.contains(sequence) {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Boolean operands, form, or reference acyclicity is invalid"),
            );
            continue;
        }
        if let Err(error) = entry_transform(entry, &entries, &records, global.matrix_context(), ctx)
        {
            error.non_resource()?;
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Boolean result placement is invalid"),
            );
            continue;
        }
        decoded.insert(*sequence);
        operands.extend(
            boolean_definitions[sequence]
                .iter()
                .filter_map(|term| match term {
                    BooleanTerm::Operand(target) => Some(*target),
                    BooleanTerm::Operation => None,
                }),
        );
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 182 && entry.form == 0)
    {
        let Some(record) = super::require_retained_geometry_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let Some(tree) = pointer(record, 1).filter(|sequence| {
            decoded.contains(sequence)
                && entries
                    .get(*sequence)
                    .is_some_and(|target| target.entity_type == 180)
        }) else {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("selected-component Boolean tree pointer is invalid"),
            );
            continue;
        };
        let point_valid = (2..=4).all(|index| record.number(index).is_some());
        if !point_valid || entry.status.use_flag(global.global_table()) != Some(UseFlag::Other) {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("selected-component point or entity-use flag is invalid"),
            );
            continue;
        }
        if let Err(error) = entry_transform(entry, &entries, &records, global.matrix_context(), ctx)
        {
            error.non_resource()?;
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("selected-component placement is invalid"),
            );
            continue;
        }
        decoded.insert(entry.sequence);
        operands.insert(tree);
    }

    for sequence in decoded.difference(&operands) {
        let Some(entry) = entries.get(*sequence).copied() else {
            continue;
        };
        super::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::CsgSolidUnsynthesized,
            format_args!(
                "IGES entity type {} form {} is a constructed solid and has no body",
                entry.entity_type, entry.form
            ),
        );
    }

    Ok(ProjectionOutcome { decoded, losses })
}

#[cfg(test)]
mod tests;
