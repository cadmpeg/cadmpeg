// SPDX-License-Identifier: Apache-2.0
//! SKAMP solver constraint emission and locus compatibility.

use super::super::sketch_ids::{sketch_constraint_id, sketch_entity_id};
use crate::decode::section::relation::{
    NativeOperand, OperandField, SameCoordinate, SectionLocus, SectionRelation, SectionRelationKind,
};
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::axis::SectionAxis;
use crate::decode::sketch::coordinates::resolved_section_points;
use crate::decode::sketch_transfer::identity::section_entity_external_ids;
use crate::decode::sketch_transfer::loci::{
    section_skamp_active, section_skamp_center_entity, section_skamp_circular_entity,
    section_skamp_curve_entity, section_skamp_incidence_locus, section_skamp_is_arc,
    section_skamp_is_line, section_skamp_is_point, section_skamp_line_pair, section_skamp_locus,
    section_skamp_midpoint, section_skamp_oriented_line, section_skamp_point_locus,
    section_skamp_same_coordinate, section_skamp_same_coordinate_axis, section_skamp_tangent_loci,
    unique_bounded_curve_segment,
};
use crate::feature::definitions::SolverSubtable;
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use std::collections::BTreeMap;

pub(in super::super) fn section_skamp_constraints_for_geometry(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
    geometry: Option<&BTreeMap<SketchEntityId, SectionGeometry>>,
) -> Result<Vec<(SectionRelation, usize)>, cadmpeg_core::CodecError> {
    let Some(relations) = &definition.relations else {
        return Ok(Vec::new());
    };
    let resolved_points =
        if relations.skamps().iter().any(|skamp| {
            section_skamp_active(skamp.status) && matches!(skamp.kind, 15 | 17 | 30 | 31)
        }) {
            Some(resolved_section_points(ctx, definition)?)
        } else {
            None
        };
    let complete_skamps = relations
        .skamps
        .as_ref()
        .is_none_or(SolverSubtable::is_complete);
    let mut skamp_id_counts = BTreeMap::<u32, usize>::new();
    for skamp in relations.skamps() {
        *skamp_id_counts.entry(skamp.id).or_default() += 1;
    }
    let available_entities = if let Some(geometry) = geometry {
        let mut ids = std::collections::BTreeSet::new();
        for entity_id in relations
            .skamps()
            .iter()
            .flat_map(|skamp| &skamp.items)
            .map(|item| item.entity_id)
        {
            if sketch_entity_id(sketch, entity_id).is_some_and(|id| geometry.contains_key(&id)) {
                ids.insert(entity_id);
            }
        }
        ids
    } else {
        section_entity_external_ids(definition)
    };
    let mut constraints = Vec::new();
    for skamp in relations.skamps() {
        let candidate = (|| {
            let unique_skamp_id = complete_skamps && skamp_id_counts.get(&skamp.id) == Some(&1);
            let joined_equation_id = if unique_skamp_id
                && relations
                    .triples
                    .as_ref()
                    .is_none_or(SolverSubtable::is_complete)
            {
                let mut equation_ids = relations
                    .triples()
                    .iter()
                    .filter(|triple| triple.skamp_id == Some(skamp.id))
                    .filter_map(|triple| triple.equation_id);
                let equation_id = equation_ids.next();
                equation_id.filter(|_| equation_ids.next().is_none())
            } else {
                None
            };
            let active = section_skamp_active(skamp.status);
            let native_constraint = || {
                let mut entities = Vec::new();
                for item in skamp
                    .items
                    .iter()
                    .filter(|item| available_entities.contains(&item.entity_id))
                {
                    let Some(id) = sketch_entity_id(sketch, item.entity_id) else {
                        continue;
                    };
                    entities.push(id);
                }
                let mut operands = Vec::new();
                for item in &skamp.items {
                    operands.push(NativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("skamp_ptr"),
                        field: Some(OperandField {
                            name: cadmpeg_core::nonblank_literal!("items.entity_id"),
                            role: Some(item.sense),
                        }),
                        object_index: item.entity_id,
                    });
                }
                if let Some(equation_id) = joined_equation_id {
                    operands.push(NativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("triples_ptr"),
                        field: Some(OperandField {
                            name: cadmpeg_core::nonblank_literal!("equation_id"),
                            role: None,
                        }),
                        object_index: equation_id,
                    });
                }
                let mut native_properties = BTreeMap::new();
                if !unique_skamp_id {
                    let key = "id".to_owned();
                    let value = format!("{}", skamp.id);
                    native_properties.insert(key, value);
                }
                SectionRelationKind::Native {
                    native_kind: cadmpeg_core::nonblank_literal!("creo:skamp:{}", skamp.kind),
                    native_state: Some(u64::from(skamp.status)),
                    native_flags: Some(u64::from(skamp.flags)),
                    native_properties,
                    entities,
                    parameter: None,
                    operands,
                }
            };
            let item_geometry = |item: &crate::feature::definitions::FeatureSkampItem| {
                let entity = sketch_entity_id(sketch, item.entity_id)?;
                geometry?.get(&entity)
            };
            let inactive_curve_entity = |item: &crate::feature::definitions::FeatureSkampItem| {
                (!active
                    && item.sense == 0
                    && item_geometry(item).is_some_and(|geometry| {
                        matches!(
                            geometry,
                            SectionGeometry::Line { .. }
                                | SectionGeometry::ReferenceLine { .. }
                                | SectionGeometry::Circle { .. }
                                | SectionGeometry::Arc { .. }
                                | SectionGeometry::Nurbs { .. }
                        ) || matches!(geometry,
                            SectionGeometry::Native { native_kind }
                                if matches!(
                                    native_kind.as_str(),
                                    "line_or_arc" | "line" | "arc" | "circle" | "spline"
                                )
                        )
                    }))
                .then(|| sketch_entity_id(sketch, item.entity_id))
                .flatten()
            };
            let inactive_incidence_locus =
                |item: &crate::feature::definitions::FeatureSkampItem| {
                    section_skamp_incidence_locus(definition, sketch, item, geometry).or_else(
                        || {
                            (!active
                                && item.sense == 4
                                && item_geometry(item).is_some_and(|geometry| {
                                    matches!(
                                        geometry,
                                        SectionGeometry::Circle { .. }
                                            | SectionGeometry::Arc { .. }
                                    ) || matches!(geometry,
                                        SectionGeometry::Native { native_kind }
                                            if matches!(native_kind.as_str(), "arc" | "circle")
                                    )
                                }))
                            .then(|| {
                                sketch_entity_id(sketch, item.entity_id).map(SectionLocus::Center)
                            })
                            .flatten()
                        },
                    )
                };
            let point_entity = |item: &crate::feature::definitions::FeatureSkampItem| {
                (item.sense == 0).then_some(())?;
                if section_skamp_is_point(definition, item) {
                    return sketch_entity_id(sketch, item.entity_id);
                }
                (!active
                    && item_geometry(item).is_some_and(|geometry| {
                        matches!(geometry, SectionGeometry::Point { .. })
                            || matches!(geometry,
                                SectionGeometry::Native { native_kind } if native_kind == "point"
                            )
                    }))
                .then(|| sketch_entity_id(sketch, item.entity_id))
                .flatten()
            };
            let inactive_point_locus = |item: &crate::feature::definitions::FeatureSkampItem| {
                section_skamp_point_locus(definition, sketch, item)
                    .or_else(|| point_entity(item).map(SectionLocus::Entity))
                    .or_else(|| inactive_incidence_locus(item))
            };
            let mut constraint_definition = if unique_skamp_id {
                match (skamp.kind, skamp.items.as_slice()) {
                    (0, [first, second])
                        if section_skamp_center_entity(definition, sketch, first).is_some()
                            && section_skamp_center_entity(definition, sketch, second)
                                .is_some() =>
                    {
                        SectionRelationKind::Concentric {
                            first: section_skamp_center_entity(definition, sketch, first)?,
                            second: section_skamp_center_entity(definition, sketch, second)?,
                        }
                    }
                    (0, [first, second])
                        if section_skamp_incidence_locus(definition, sketch, first, geometry)
                            .is_some()
                            && section_skamp_incidence_locus(
                                definition, sketch, second, geometry,
                            )
                            .is_some() =>
                    {
                        let loci = [
                            section_skamp_incidence_locus(definition, sketch, first, geometry)?,
                            section_skamp_incidence_locus(definition, sketch, second, geometry)?,
                        ];
                        SectionRelationKind::CoincidentLoci { loci }
                    }
                    (3, [first, second]) => {
                        if let (Some(first), Some(second)) =
                            (point_entity(first), point_entity(second))
                        {
                            let loci = [SectionLocus::Entity(first), SectionLocus::Entity(second)];
                            SectionRelationKind::CoincidentLoci { loci }
                        } else {
                            let directed = [(first, second), (second, first)];
                            let point_on_curve = crate::decode::uniqueness::exactly_one(
                                directed.into_iter().filter_map(|(curve, point)| {
                                    Some((
                                        section_skamp_curve_entity(definition, sketch, curve)
                                            .or_else(|| inactive_curve_entity(curve))?,
                                        inactive_incidence_locus(point)?,
                                    ))
                                }),
                            );
                            if let Some((entity, point)) = point_on_curve {
                                SectionRelationKind::PointOnObject { point, entity }
                            } else {
                                let point_coincidence = crate::decode::uniqueness::exactly_one(
                                    directed.into_iter().filter_map(|(point, locus)| {
                                        Some([
                                            SectionLocus::Entity(point_entity(point)?),
                                            inactive_incidence_locus(locus)?,
                                        ])
                                    }),
                                );
                                if let Some(loci) = point_coincidence {
                                    SectionRelationKind::CoincidentLoci { loci }
                                } else {
                                    native_constraint()
                                }
                            }
                        }
                    }
                    (kind @ (1 | 2), [item]) => {
                        match section_skamp_oriented_line(definition, sketch, item, geometry) {
                            Some(entity) if kind == 1 => SectionRelationKind::Horizontal { entity },
                            Some(entity) => SectionRelationKind::Vertical { entity },
                            None => native_constraint(),
                        }
                    }
                    (4, [first, second]) => {
                        if let Some([first, second]) = section_skamp_tangent_loci(
                            definition,
                            sketch,
                            (first, second),
                            active,
                            geometry,
                        ) {
                            SectionRelationKind::TangentLoci { first, second }
                        } else if section_skamp_curve_entity(definition, sketch, first).is_some()
                            && section_skamp_curve_entity(definition, sketch, second).is_some()
                        {
                            SectionRelationKind::Tangent {
                                first: section_skamp_curve_entity(definition, sketch, first)?,
                                second: section_skamp_curve_entity(definition, sketch, second)?,
                            }
                        } else {
                            native_constraint()
                        }
                    }
                    (5, [first, second]) => {
                        match (
                            section_skamp_curve_entity(definition, sketch, first),
                            section_skamp_curve_entity(definition, sketch, second),
                        ) {
                            (Some(first), Some(second)) => {
                                SectionRelationKind::Perpendicular { first, second }
                            }
                            _ => native_constraint(),
                        }
                    }
                    (6, [first, second])
                        if section_skamp_circular_entity(definition, sketch, first).is_some()
                            && section_skamp_circular_entity(definition, sketch, second)
                                .is_some() =>
                    {
                        SectionRelationKind::Equal {
                            first: section_skamp_circular_entity(definition, sketch, first)?,
                            second: section_skamp_circular_entity(definition, sketch, second)?,
                        }
                    }
                    (7, [first, second])
                        if section_skamp_line_pair(definition, sketch, first, second).is_some() =>
                    {
                        let [first, second] =
                            section_skamp_line_pair(definition, sketch, first, second)?;
                        SectionRelationKind::Parallel { first, second }
                    }
                    (8, [first, second])
                        if section_skamp_line_pair(definition, sketch, first, second).is_some() =>
                    {
                        let [first, second] =
                            section_skamp_line_pair(definition, sketch, first, second)?;
                        SectionRelationKind::Equal { first, second }
                    }
                    (9, [first, second])
                        if section_skamp_line_pair(definition, sketch, first, second).is_some() =>
                    {
                        let [first, second] =
                            section_skamp_line_pair(definition, sketch, first, second)?;
                        SectionRelationKind::Collinear { first, second }
                    }
                    (9, [first, second])
                        if first.sense == 0
                            && second.sense == 0
                            && ((section_skamp_is_line(definition, first)
                                && section_skamp_is_point(definition, second))
                                || (section_skamp_is_point(definition, first)
                                    && section_skamp_is_line(definition, second))) =>
                    {
                        let (line, point) = if section_skamp_is_line(definition, first) {
                            (first, second)
                        } else {
                            (second, first)
                        };
                        SectionRelationKind::PointOnObject {
                            point: section_skamp_locus(definition, sketch, point)?,
                            entity: sketch_entity_id(sketch, line.entity_id)?,
                        }
                    }
                    (kind @ (10 | 11), [item])
                        if item.sense == 0 && section_skamp_is_arc(definition, item) =>
                    {
                        SectionRelationKind::ArcAngle {
                            entity: sketch_entity_id(sketch, item.entity_id)?,
                            angle: if kind == 10 {
                                PositiveAngle::QUARTER_TURN
                            } else {
                                PositiveAngle::HALF_TURN
                            },
                        }
                    }
                    (kind @ (12 | 13), [item])
                        if item.sense == 0 && section_skamp_is_arc(definition, item) =>
                    {
                        let entity = sketch_entity_id(sketch, item.entity_id)?;
                        let first = SectionLocus::Start(entity.clone());
                        let second = SectionLocus::End(entity);
                        let axis = if kind == 12 {
                            SectionAxis::V
                        } else {
                            SectionAxis::U
                        };
                        SectionRelationKind::SameCoordinate {
                            relation: SameCoordinate::try_new(first, second, axis).ok()?,
                        }
                    }
                    (37, [source, result])
                        if source.sense == 0
                            && result.sense == 0
                            && source
                                .entity_id
                                .checked_add(1)
                                .is_some_and(|expected| expected == result.entity_id)
                            && definition
                                .trim_entities
                                .iter()
                                .filter(|table| table.has_unique_external_ids())
                                .flat_map(|table| &table.rows)
                                .any(|row| row.external_id == result.entity_id) =>
                    {
                        let source = sketch_entity_id(sketch, source.entity_id)?;
                        let result = sketch_entity_id(sketch, result.entity_id)?;
                        let geometry_agrees = geometry.is_none_or(|geometry| {
                            geometry
                                .get(&source)
                                .zip(geometry.get(&result))
                                .is_none_or(|(source, result)| source == result)
                        });
                        if geometry_agrees {
                            SectionRelationKind::ProjectedCopy { source, result }
                        } else {
                            native_constraint()
                        }
                    }
                    (33, [item])
                        if skamp.flags == 34
                            && item.sense == 10
                            && unique_bounded_curve_segment(definition, item.entity_id)
                                .is_some() =>
                    {
                        SectionRelationKind::Fixed {
                            entity: sketch_entity_id(sketch, item.entity_id)?,
                        }
                    }
                    (14, [axis, first, second])
                        if axis.sense == 0
                            && section_skamp_is_line(definition, axis)
                            && section_skamp_point_locus(definition, sketch, first).is_some()
                            && section_skamp_point_locus(definition, sketch, second).is_some() =>
                    {
                        SectionRelationKind::Symmetric {
                            first: section_skamp_point_locus(definition, sketch, first)?,
                            second: section_skamp_point_locus(definition, sketch, second)?,
                            axis: sketch_entity_id(sketch, axis.entity_id)?,
                        }
                    }
                    (14, [center, first, second])
                        if point_entity(center).is_some()
                            && inactive_point_locus(first).is_some()
                            && inactive_point_locus(second).is_some() =>
                    {
                        SectionRelationKind::PointSymmetric {
                            first: inactive_point_locus(first)?,
                            second: inactive_point_locus(second)?,
                            center: SectionLocus::Entity(point_entity(center)?),
                        }
                    }
                    (15 | 17 | 30 | 31, [_, _]) => {
                        if let Some((first, second, axis)) = section_skamp_same_coordinate(
                            definition,
                            sketch,
                            skamp,
                            active,
                            resolved_points.as_ref(),
                        ) {
                            SectionRelationKind::SameCoordinate {
                                relation: SameCoordinate::try_new(first, second, axis).ok()?,
                            }
                        } else if !active {
                            match skamp.items.as_slice() {
                                [first, second] => match (
                                    inactive_point_locus(first),
                                    inactive_point_locus(second),
                                    section_skamp_same_coordinate_axis(skamp),
                                ) {
                                    (Some(first), Some(second), Some(axis)) => {
                                        match SameCoordinate::try_new(first, second, axis) {
                                            Ok(relation) => {
                                                SectionRelationKind::SameCoordinate { relation }
                                            }
                                            Err(_) => native_constraint(),
                                        }
                                    }
                                    _ => native_constraint(),
                                },
                                _ => native_constraint(),
                            }
                        } else {
                            native_constraint()
                        }
                    }
                    (35, [first, second]) => {
                        if let Some((point, entity)) =
                            section_skamp_midpoint(definition, sketch, first, second, geometry)
                        {
                            SectionRelationKind::Midpoint { point, entity }
                        } else {
                            native_constraint()
                        }
                    }
                    _ => native_constraint(),
                }
            } else {
                native_constraint()
            };
            if geometry.is_some_and(|geometry| {
                !sketch_constraint_loci_compatible_with_policy(
                    &constraint_definition,
                    geometry,
                    !active,
                )
            }) {
                constraint_definition = native_constraint();
            }
            let id = if unique_skamp_id {
                sketch_constraint_id(sketch, format_args!("skamp:{}", skamp.id))?
            } else {
                sketch_constraint_id(sketch, format_args!("skamp:offset:{}", skamp.offset))?
            };
            Some((
                SectionRelation::new(id, constraint_definition, Some(active))?,
                skamp.offset,
            ))
        })();
        if let Some(candidate) = candidate {
            constraints.push(candidate);
        }
    }
    Ok(constraints)
}

#[cfg(test)]
pub(in super::super) fn sketch_constraint_loci_compatible(
    definition: &SectionRelationKind,
    geometry: &BTreeMap<SketchEntityId, SectionGeometry>,
) -> bool {
    sketch_constraint_loci_compatible_with_policy(definition, geometry, false)
}

fn sketch_constraint_loci_compatible_with_policy(
    definition: &SectionRelationKind,
    geometry: &BTreeMap<SketchEntityId, SectionGeometry>,
    allow_unknown_native_endpoints: bool,
) -> bool {
    let native_line_center_allowed = matches!(
        definition,
        SectionRelationKind::Midpoint {
            point: SectionLocus::Center(_),
            ..
        }
    );
    let locus_compatible = |locus: &SectionLocus| {
        geometry
            .get(locus.entity())
            .is_some_and(|geometry| match locus {
                SectionLocus::Entity(_) => true,
                SectionLocus::Start(_) | SectionLocus::End(_) => {
                    !matches!(
                        geometry,
                        SectionGeometry::Point { .. } | SectionGeometry::Circle { .. }
                    ) && !matches!(geometry,
                            SectionGeometry::Native { native_kind }
                                if !(matches!(
                                    native_kind.as_str(),
                                    "bounded_curve" | "line_or_arc" | "line" | "arc" | "spline"
                                ) || allow_unknown_native_endpoints
                                    && native_kind == "solver_only_section_entity")
                    )
                }
                SectionLocus::Center(_) => {
                    matches!(
                        geometry,
                        SectionGeometry::Circle { .. }
                            | SectionGeometry::Arc { .. }
                            | SectionGeometry::Ellipse { .. }
                    ) || matches!(geometry,
                        SectionGeometry::Native { native_kind }
                            if matches!(native_kind.as_str(), "circle" | "arc")
                                // A centered type-47 row retains its center on a native line.
                                || native_line_center_allowed && native_kind == "line"
                    )
                }
            })
    };
    let loci_compatible = matches!(definition, SectionRelationKind::Native { .. })
        || definition.loci().into_iter().all(locus_compatible)
            && definition
                .entities()
                .into_iter()
                .all(|entity| geometry.contains_key(entity));
    // A relation whose entity kind the IR refuses retains its native form.
    let kind_compatible = match definition {
        SectionRelationKind::Midpoint { entity, .. } => {
            geometry.get(entity).is_some_and(|geometry| {
                matches!(
                    geometry,
                    SectionGeometry::Line { .. }
                        | SectionGeometry::Arc { .. }
                        | SectionGeometry::Ellipse {
                            bounds: Some(_),
                            ..
                        }
                        | SectionGeometry::Nurbs { .. }
                        | SectionGeometry::Native { .. }
                )
            })
        }
        SectionRelationKind::ArcAngle { entity, .. } => {
            geometry.get(entity).is_some_and(|geometry| {
                matches!(
                    geometry,
                    SectionGeometry::Arc { .. } | SectionGeometry::Native { .. }
                )
            })
        }
        _ => true,
    };
    loci_compatible && kind_compatible
}

#[cfg(test)]
mod tests {
    use super::sketch_constraint_loci_compatible_with_policy;
    use crate::decode::section::relation::{SectionLocus, SectionRelationKind};
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::sketches::{SketchEntityId, SketchGeometryDefinition};
    use std::collections::BTreeMap;

    fn make_definition(duplicate: bool) -> crate::feature::definitions::FeatureDefinition {
        let row = crate::feature::definitions::FeatureSkamp {
            id: 3,
            kind: 99,
            flags: 0,
            status: 1,
            items: vec![crate::feature::definitions::FeatureSkampItem {
                entity_id: 7,
                sense: 0,
            }],
            offset: 0,
        };
        let rows = if duplicate {
            vec![
                row.clone(),
                crate::feature::definitions::FeatureSkamp { offset: 1, ..row },
            ]
        } else {
            vec![row]
        };
        crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: u32::try_from(rows.len()).expect("fixture value fits u32"),
                entity_ref: None,
                rows: Vec::new(),
                skamps: Some(crate::feature::definitions::SolverSubtable::Declared {
                    rows_end: None,
                    header: crate::feature::definitions::FeatureSolverTableHeader {
                        declared_count: u32::try_from(rows.len()).expect("fixture value fits u32"),
                        entity_ref: 1,
                        offset: 0,
                    },
                    rows,
                }),
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        }
    }

    #[test]
    fn skamp_arc_endpoint_kinds_emit_same_coordinate_constraint() {
        for kind in [12, 13] {
            let mut definition = make_definition(false);
            let Some(crate::feature::definitions::SolverSubtable::Declared { rows, .. }) =
                definition
                    .relations
                    .as_mut()
                    .expect("relations")
                    .skamps
                    .as_mut()
            else {
                panic!("declared SKAMP rows");
            };
            rows[0].kind = kind;
            definition.order_table = Some(crate::feature::definitions::FeatureOrderTable {
                declared_count: 1,
                has_prototype: false,
                entity_ref: None,
                rows: vec![crate::feature::definitions::FeatureOrderRow {
                    external_id: 7,
                    internal_id: 7,
                    bitmask: 0,
                    offset: 0,
                }],
                offset: 0,
            });
            definition.saved_section = Some(crate::feature::definitions::FeatureSavedSection {
                entities: vec![crate::feature::definitions::FeatureSavedEntity::Arc(
                    crate::feature::definitions::FeatureSavedArc {
                        entity_id: 7,
                        center: [Some(0.0); 3],
                        radius: Some(1.0),
                        endpoints: [
                            [Some(1.0), Some(0.0), Some(0.0)],
                            [Some(-1.0), Some(0.0), Some(0.0)],
                        ],
                        parameters: [Some(0.0), Some(std::f64::consts::PI)],
                        body: Vec::new(),
                        offset: 0,
                    },
                )],
                offset: 0,
            });
            let sketch =
                cadmpeg_ir::sketches::SketchId::mint("creo:model:sketch#1").expect("sketch");
            let constraints = crate::decode::with_service_context(|ctx| {
                super::section_skamp_constraints_for_geometry(ctx, &definition, &sketch, None)
            })
            .expect("compute the section SKAMP constraints for geometry");
            assert_eq!(constraints.len(), 1);
            assert!(matches!(
                &constraints[0].0.kind,
                SectionRelationKind::SameCoordinate { .. }
            ));
        }
    }

    #[test]
    fn native_skamp_constraints_emit_one_per_row() {
        let sketch = cadmpeg_ir::sketches::SketchId::mint("creo:model:sketch#1")
            .expect("valid sketch identity");
        let entity =
            crate::decode::sketch_ids::sketch_entity_id(&sketch, 7).expect("valid entity identity");
        let geometry = BTreeMap::from([(
            entity,
            SectionGeometry::point(Point2::new(0.0, 0.0)).expect("valid point geometry"),
        )]);
        for duplicate in [false, true] {
            let definition = make_definition(duplicate);
            let constraints = crate::decode::with_service_context(|ctx| {
                super::section_skamp_constraints_for_geometry(
                    ctx,
                    &definition,
                    &sketch,
                    Some(&geometry),
                )
            })
            .expect("compute the section SKAMP constraints for geometry");
            assert_eq!(constraints.len(), if duplicate { 2 } else { 1 });
        }
    }

    #[test]
    fn skamp_native_and_coincident_constraints_resolve() {
        let mut definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 1,
                entity_ref: None,
                rows: Vec::new(),
                skamps: Some(crate::feature::definitions::SolverSubtable::Declared {
                    rows_end: None,
                    header: crate::feature::definitions::FeatureSolverTableHeader {
                        declared_count: 1,
                        entity_ref: 1,
                        offset: 0,
                    },
                    rows: vec![crate::feature::definitions::FeatureSkamp {
                        id: 3,
                        kind: 99,
                        flags: 0,
                        status: 1,
                        items: vec![crate::feature::definitions::FeatureSkampItem {
                            entity_id: 7,
                            sense: 0,
                        }],
                        offset: 0,
                    }],
                }),
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        };
        let sketch = cadmpeg_ir::sketches::SketchId::mint("creo:model:sketch#1")
            .expect("valid sketch identity");
        let entity =
            crate::decode::sketch_ids::sketch_entity_id(&sketch, 7).expect("valid entity identity");
        let mut geometry = BTreeMap::from([(
            entity,
            SectionGeometry::point(Point2::new(0.0, 0.0)).expect("valid point geometry"),
        )]);
        let constraints = crate::decode::with_service_context(|ctx| {
            super::section_skamp_constraints_for_geometry(
                ctx,
                &definition,
                &sketch,
                Some(&geometry),
            )
        })
        .expect("build the section SKAMP constraints for the geometry");
        assert_eq!(constraints.len(), 1);

        let Some(relations) = definition.relations.as_mut() else {
            panic!("fixture relation table");
        };
        let Some(crate::feature::definitions::SolverSubtable::Declared { rows, .. }) =
            relations.skamps.as_mut()
        else {
            panic!("fixture skamp table");
        };
        rows[0].kind = 3;
        rows[0].status = 0;
        rows[0]
            .items
            .push(crate::feature::definitions::FeatureSkampItem {
                entity_id: 8,
                sense: 0,
            });
        let second_entity =
            crate::decode::sketch_ids::sketch_entity_id(&sketch, 8).expect("valid entity identity");
        geometry.insert(
            second_entity,
            SectionGeometry::point(Point2::new(1.0, 0.0)).expect("valid point geometry"),
        );
        let constraints = crate::decode::with_service_context(|ctx| {
            super::section_skamp_constraints_for_geometry(
                ctx,
                &definition,
                &sketch,
                Some(&geometry),
            )
        })
        .expect("build the section SKAMP constraints for the geometry");
        assert_eq!(constraints.len(), 1);
    }

    #[test]
    fn typed_skamp_coincident_constraint_resolves() {
        let sketch = cadmpeg_ir::sketches::SketchId::mint("creo:model:sketch#1")
            .expect("valid sketch identity");
        let definition = crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(1),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(crate::feature::definitions::FeatureRelationTable {
                rows_end: None,
                declared_count: 1,
                entity_ref: None,
                rows: Vec::new(),
                skamps: Some(crate::feature::definitions::SolverSubtable::Declared {
                    rows_end: None,
                    header: crate::feature::definitions::FeatureSolverTableHeader {
                        declared_count: 1,
                        entity_ref: 1,
                        offset: 0,
                    },
                    rows: vec![crate::feature::definitions::FeatureSkamp {
                        id: 3,
                        kind: 3,
                        flags: 0,
                        status: 0,
                        items: vec![
                            crate::feature::definitions::FeatureSkampItem {
                                entity_id: 7,
                                sense: 0,
                            },
                            crate::feature::definitions::FeatureSkampItem {
                                entity_id: 8,
                                sense: 0,
                            },
                        ],
                        offset: 0,
                    }],
                }),
                triples: None,
                offset: 0,
            }),
            saved_section: None,
            offset: 0,
        };
        let geometry = BTreeMap::from([7, 8].map(|external_id| {
            (
                crate::decode::sketch_ids::sketch_entity_id(&sketch, external_id).expect("entity"),
                SectionGeometry::point(Point2::new(f64::from(external_id), 0.0)).expect("point"),
            )
        }));
        let constraints = crate::decode::with_service_context(|ctx| {
            super::section_skamp_constraints_for_geometry(
                ctx,
                &definition,
                &sketch,
                Some(&geometry),
            )
        })
        .expect("compute the section SKAMP constraints for geometry");
        assert_eq!(constraints.len(), 1);
    }

    #[test]
    fn typed_entity_relations_require_every_entity_in_the_emitted_geometry() {
        let first =
            SketchEntityId::mint("synthetic:test:relation#first").expect("valid test fixture");
        let second =
            SketchEntityId::mint("synthetic:test:relation#second").expect("valid test fixture");
        let axis =
            SketchEntityId::mint("synthetic:test:relation#axis").expect("valid test fixture");
        let geometry = BTreeMap::from([
            (
                first.clone(),
                SectionGeometry::point(Point2::new(0.0, 0.0)).expect("valid test fixture"),
            ),
            (
                second.clone(),
                SectionGeometry::point(Point2::new(1.0, 0.0)).expect("valid test fixture"),
            ),
        ]);
        let symmetry = SectionRelationKind::Symmetric {
            first: SectionLocus::Entity(first.clone()),
            second: SectionLocus::Entity(second.clone()),
            axis: axis.clone(),
        };
        assert!(!sketch_constraint_loci_compatible_with_policy(
            &symmetry, &geometry, false,
        ));

        let projected = SectionRelationKind::ProjectedCopy {
            source: first.clone(),
            result: axis.clone(),
        };
        assert!(!sketch_constraint_loci_compatible_with_policy(
            &projected, &geometry, false,
        ));

        let mut complete = geometry;
        complete.insert(
            axis.clone(),
            SectionGeometry::reference_line(Point2::new(0.0, 0.0), Point2::new(0.0, 1.0))
                .expect("valid test fixture"),
        );
        assert!(sketch_constraint_loci_compatible_with_policy(
            &symmetry, &complete, false,
        ));
        assert!(sketch_constraint_loci_compatible_with_policy(
            &projected, &complete, false,
        ));
    }

    #[test]
    fn midpoint_and_arc_angle_targets_admit_only_their_neutral_entity_kinds() {
        use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle};

        let entity = |name: &str| {
            SketchEntityId::mint(format!("synthetic:test:target#{name}"))
                .expect("valid test fixture")
        };
        let target = entity("target");
        let point = entity("point");
        let with_target = |geometry: SectionGeometry| {
            BTreeMap::from([
                (
                    point.clone(),
                    SectionGeometry::point(Point2::new(0.0, 0.0)).expect("valid test fixture"),
                ),
                (target.clone(), geometry),
            ])
        };
        let ellipse = |bounds| {
            SectionGeometry::ellipse(
                Point2::new(0.0, 0.0),
                Angle::ZERO,
                [
                    Length::new(2.0).expect("valid test fixture"),
                    Length::new(1.0).expect("valid test fixture"),
                ],
                bounds,
            )
            .expect("valid test fixture")
        };
        let point_target =
            with_target(SectionGeometry::point(Point2::new(1.0, 0.0)).expect("valid test fixture"));
        let line = with_target(
            SectionGeometry::line(Point2::new(-1.0, 0.0), Point2::new(1.0, 0.0))
                .expect("valid test fixture"),
        );
        let reference_line = with_target(
            SectionGeometry::reference_line(Point2::new(-1.0, 0.0), Point2::new(2.0, 0.0))
                .expect("valid test fixture"),
        );
        let native_line = with_target(SectionGeometry::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("reference_line")
                .expect("valid test fixture"),
        });
        let arc = with_target(
            SectionGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(1.0).expect("valid test fixture"),
                Angle::new(0.0).expect("valid test fixture"),
                Angle::new(1.0).expect("valid test fixture"),
            )
            .expect("valid test fixture"),
        );
        let circle = with_target(
            SectionGeometry::circle(
                Point2::new(0.0, 0.0),
                Length::new(1.0).expect("valid test fixture"),
            )
            .expect("valid test fixture"),
        );
        let full_ellipse = with_target(ellipse(None));
        let bounded_ellipse = with_target(ellipse(Some([
            Angle::ZERO,
            Angle::new(1.0).expect("valid test fixture"),
        ])));

        let midpoint = SectionRelationKind::Midpoint {
            point: SectionLocus::Entity(point.clone()),
            entity: target.clone(),
        };
        let arc_angle = SectionRelationKind::ArcAngle {
            entity: target.clone(),
            angle: PositiveAngle::QUARTER_TURN,
        };
        // Each row states whether the midpoint and arc-angle
        // relations admit the target geometry.
        for (geometry, admitted) in [
            (&point_target, [false, false]),
            (&line, [true, false]),
            (&reference_line, [false, false]),
            (&native_line, [true, true]),
            (&arc, [true, true]),
            (&circle, [false, false]),
            (&full_ellipse, [false, false]),
            (&bounded_ellipse, [true, false]),
        ] {
            for (relation, admitted) in [&midpoint, &arc_angle].into_iter().zip(admitted) {
                let compatible =
                    sketch_constraint_loci_compatible_with_policy(relation, geometry, false);
                assert_eq!(compatible, admitted, "{relation:?} on {geometry:?}");
                let arena = relation.arena(None).expect("arena relation");
                let (restricted, restriction) = arena
                    .kind()
                    .entity_kind_restriction()
                    .expect("a restricted relation");
                assert_eq!(restricted, &target);
                let target_geometry = geometry.get(&target).expect("target geometry");
                assert_eq!(
                    compatible,
                    restriction.admits(
                        crate::decode::arenas::section::arena_geometry(target_geometry)
                            .expect("arena geometry")
                            .definition()
                    ),
                    "the Creo gate and the IR rule disagree on {relation:?} on {geometry:?}"
                );
            }
        }
    }

    /// Decode one `FeatDefs` section. Its skamp table starts with a type-35
    /// incidence between entity 42 and the type-5 point entity 43 at section
    /// point 9, followed by `further_skamps`, each closed by the table trailer.
    fn decode_type35_section(
        variables: &[(u8, u8, &[u8])],
        target_row: [u8; 12],
        further_skamps: &[&[u8]],
    ) -> cadmpeg_ir::codec::DecodeResult {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};

        let mut payload = b"feat_defs_40\0var_arr\0\xf8".to_vec();
        payload.push(u8::try_from(variables.len()).expect("small test fixture"));
        payload.extend_from_slice(b"\xf7\x01\xfb\xe2\xf1\xf7\x01\xe2");
        for (uvar, (variable_type, point, value)) in (1_u8..).zip(variables) {
            payload.extend_from_slice(&[*variable_type, *point]);
            payload.extend_from_slice(value);
            payload.extend_from_slice(&[0x0f, 1, 0, uvar, 0xe2]);
        }
        payload.extend_from_slice(b"segtab_ptr\0\xf8\x02\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2");
        payload.extend_from_slice(&target_row);
        payload.extend_from_slice(&[0xe2, 0xe3]);
        payload.extend_from_slice(&[5, 0, 0, 0, 9, 0xf6, 0xf6, 0, 0xf6, 0xf6, 0xf6, 43, 0xe2]);
        payload.extend_from_slice(b"relat_ptr\0\xf8\x01\xf7\x6a\xfb\xe2skamp_ptr\0\xf3\xf8");
        payload.push(u8::try_from(further_skamps.len() + 1).expect("small test fixture"));
        payload.extend_from_slice(
            b"\xf7\x6b\xfb\xe2\
              \xe0\x01id\0\x05\xe0\x01type\0\x23\xe0\x01flags\0\x00\
              \xe0\x01status\0\x01\xe0\x01items\0\xf8\x02\xf7\x6c\xfb\xe2\
              \xe0\x01ent_id\0\x2a\xe0\x01sense\0\x00\xf1\xf7\x6c\xe2\
              \x2b\x00\xf3\xf7\x6b\xe2",
        );
        for skamp in further_skamps {
            payload.extend_from_slice(skamp);
            payload.extend_from_slice(b"\xf3\xf7\x6b\xe2");
        }
        payload.extend_from_slice(b"dimtab_ptr\0");
        crate::CreoCodec
            .decode(
                &mut std::io::Cursor::new(crate::test_support::build_prt(
                    "c",
                    &[("FeatDefs", payload)],
                )),
                &DecodeOptions::default(),
            )
            .expect("decode")
    }

    const X: [u8; 8] = [0x46, 0x08, 0, 0, 0, 0, 0, 0];
    /// A type-25 section-reference row with external identifier 42 and the
    /// endpoint references 7 and 8.
    const REFERENCE_LINE_ROW: [u8; 12] = [25, 0, 0, 0, 7, 8, 0xf6, 0, 0xf6, 0xf6, 0xf6, 42];

    /// Assert that the type-35 incidence retains its native form over the
    /// target entity and the point entity, and that the document validates.
    fn assert_type35_retains_its_native_form(
        result: &cadmpeg_ir::codec::DecodeResult,
        target: &SketchEntityId,
    ) {
        let model = &result.ir().model;
        let point = model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Point { .. }
                )
            })
            .expect("solved point");
        let [relation] = model
            .sketch_constraints
            .iter()
            .filter(|constraint| constraint.id.as_str().ends_with(":skamp:5"))
            .collect::<Vec<_>>()[..]
        else {
            panic!("one type-35 relation: {:#?}", model.sketch_constraints);
        };
        let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native {
            native_kind,
            entities,
            ..
        } = relation.definition.kind()
        else {
            panic!("a native type-35 relation: {relation:#?}");
        };
        assert_eq!(native_kind, "creo:skamp:35");
        assert_eq!(entities, &vec![target.clone(), point.id().clone()]);
        let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{validation:#?}");
    }

    #[test]
    fn a_midpoint_incidence_on_a_solved_reference_line_retains_its_native_form() {
        let result = decode_type35_section(
            &[
                (1, 7, &[0xe4]),
                (2, 7, &[0xe4]),
                (1, 8, &[0xe4]),
                (2, 8, &X),
                (1, 9, &X),
                (2, 9, &[0xe4]),
            ],
            REFERENCE_LINE_ROW,
            &[],
        );
        let model = &result.ir().model;
        let reference_line = model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::ReferenceLine { .. }
                )
            })
            .expect("solved reference line");
        let point = model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Point { .. }
                )
            })
            .expect("solved point");
        let [relation] = model
            .sketch_constraints
            .iter()
            .filter(|constraint| {
                !matches!(
                    constraint.definition.kind(),
                    cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native { native_kind, .. }
                        if native_kind == "creo:segtab:verhor"
                )
            })
            .collect::<Vec<_>>()[..]
        else {
            panic!("one solver relation: {:#?}", model.sketch_constraints);
        };
        let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native {
            native_kind,
            entities,
            ..
        } = relation.definition.kind()
        else {
            panic!("type-35 relation on a reference line: {relation:#?}");
        };
        assert_eq!(native_kind, "creo:skamp:35");
        assert_eq!(
            entities,
            &vec![reference_line.id().clone(), point.id().clone()]
        );
        let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{validation:#?}");
    }

    #[test]
    fn a_midpoint_incidence_on_an_unresolved_reference_line_retains_its_native_form() {
        // Endpoint 8 has no stored coordinates, so the row has no solved carrier.
        let result = decode_type35_section(
            &[
                (1, 7, &[0xe4]),
                (2, 7, &[0xe4]),
                (1, 9, &X),
                (2, 9, &[0xe4]),
            ],
            REFERENCE_LINE_ROW,
            &[],
        );
        let reference_line = result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Native { native_kind }
                        if native_kind == "reference_line"
                )
            })
            .expect("unresolved reference line");
        assert_type35_retains_its_native_form(&result, reference_line.id());
    }

    #[test]
    fn a_midpoint_incidence_on_an_unresolved_axis_line_retains_its_native_form() {
        // Entity 42 is a type-5 row at section point 10 with the vertical
        // selector. An inactive unary vertical incidence and an inactive
        // symmetry incidence with 42 as its axis make it an axis line. Point
        // 10 has no stored coordinates, so the axis has no solved carrier.
        let result = decode_type35_section(
            &[(1, 9, &X), (2, 9, &[0xe4])],
            [5, 0, 0, 0, 10, 0xf6, 0xf6, 0, 0, 0xf6, 0xf6, 42],
            &[
                b"\x06\x02\x00\x00\xf8\x01\xf7\x6c\xfb\xe2\x2a\x00",
                b"\x07\x0e\x00\x00\xf8\x03\xf7\x6c\xfb\xe2\x2a\x00\xe2\x2b\x00\xe2\x2b\x00",
            ],
        );
        let axis_line = result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    SketchGeometryDefinition::Native { native_kind } if native_kind == "line"
                )
            })
            .expect("unresolved axis line");
        assert_type35_retains_its_native_form(&result, axis_line.id());
    }

    /// An opaque `segtab` row with the unknown type 99 and external identifier
    /// `external_id`.
    fn opaque_row(external_id: u8) -> [u8; 12] {
        [
            99,
            0,
            0,
            0,
            0xf6,
            0xf6,
            0xf6,
            0,
            0xf6,
            0xf6,
            0xf6,
            external_id,
        ]
    }

    /// The decoded sketch entity with external identifier 42.
    fn entity_42(result: &cadmpeg_ir::codec::DecodeResult) -> &SketchEntityId {
        result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|entity| entity.id().as_str().ends_with(":42"))
            .expect("entity 42")
            .id()
    }

    const POINT_9: [(u8, u8, &[u8]); 2] = [(1, 9, &X), (2, 9, &[0xe4])];

    #[test]
    fn a_midpoint_target_role_does_not_make_an_opaque_row_a_midpoint_target() {
        let result = decode_type35_section(&POINT_9, opaque_row(42), &[]);
        assert_type35_retains_its_native_form(&result, entity_42(&result));
    }

    #[test]
    fn a_midpoint_target_role_does_not_make_a_solver_only_entity_a_midpoint_target() {
        // Entity 42 has no `segtab` row; the row is entity 44.
        let result = decode_type35_section(&POINT_9, opaque_row(44), &[]);
        assert_type35_retains_its_native_form(&result, entity_42(&result));
    }

    #[test]
    fn a_midpoint_target_role_does_not_make_a_bounded_curve_row_a_midpoint_target() {
        // A type-12 row between the unsolved section points 7 and 8.
        let result = decode_type35_section(
            &POINT_9,
            [12, 0, 0, 0, 7, 8, 0xf6, 0, 0xf6, 0xf6, 0xf6, 42],
            &[],
        );
        assert_type35_retains_its_native_form(&result, entity_42(&result));
    }

    #[test]
    fn an_endpoint_role_does_not_make_an_opaque_row_a_midpoint_target() {
        // An inactive type-0 incidence selects the first endpoint of entity 42.
        let result = decode_type35_section(
            &POINT_9,
            opaque_row(42),
            &[b"\x06\x00\x00\x00\xf8\x02\xf7\x6c\xfb\xe2\x2a\x02\xe2\x2b\x00"],
        );
        assert_type35_retains_its_native_form(&result, entity_42(&result));
    }

    /// The native kind of entity 42, after the document validates.
    fn native_kind_42(result: &cadmpeg_ir::codec::DecodeResult) -> &str {
        let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{validation:#?}");
        let entity = result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|entity| entity.id().as_str().ends_with(":42"))
            .expect("entity 42");
        let SketchGeometryDefinition::Native { native_kind } = entity.geometry.definition() else {
            panic!("a native entity 42: {entity:#?}");
        };
        native_kind.as_str()
    }

    #[test]
    fn a_type35_target_role_labels_an_opaque_row_line_or_arc() {
        let result = decode_type35_section(&POINT_9, opaque_row(42), &[]);
        assert_eq!(native_kind_42(&result), "line_or_arc");
    }

    #[test]
    fn a_type35_target_role_labels_a_solver_only_entity_line_or_arc() {
        // Entity 42 has no `segtab` row; the row is entity 44.
        let result = decode_type35_section(&POINT_9, opaque_row(44), &[]);
        assert_eq!(native_kind_42(&result), "line_or_arc");
    }

    #[test]
    fn a_unary_line_role_makes_an_opaque_row_a_midpoint_target() {
        // An inactive unary vertical incidence on entity 42.
        let result = decode_type35_section(
            &POINT_9,
            opaque_row(42),
            &[b"\x06\x02\x00\x00\xf8\x01\xf7\x6c\xfb\xe2\x2a\x00"],
        );
        let model = &result.ir().model;
        let [relation] = model
            .sketch_constraints
            .iter()
            .filter(|constraint| constraint.id.as_str().ends_with(":skamp:5"))
            .collect::<Vec<_>>()[..]
        else {
            panic!("one type-35 relation: {:#?}", model.sketch_constraints);
        };
        let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Midpoint {
            point: cadmpeg_ir::sketches::SketchLocus::Entity(point),
            entity,
        } = relation.definition.kind()
        else {
            panic!("a midpoint relation: {relation:#?}");
        };
        assert!(point.as_str().ends_with(":43"), "{point:?}");
        assert_eq!(entity, entity_42(&result));
        let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{validation:#?}");
    }
}
