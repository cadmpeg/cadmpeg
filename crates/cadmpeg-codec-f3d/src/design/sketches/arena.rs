// SPDX-License-Identifier: Apache-2.0
//! The sketch arenas of the old model, as copies of the sketch read.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::scalar::{Length, PositiveReal};
use cadmpeg_ir::sketches::{
    NativeOperandField, OffsetParameter, Sketch, SketchAxis, SketchCircularPattern,
    SketchCircularPatternInstance, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchCoordinateAxis, SketchDistanceMeasurement, SketchEntity,
    SketchEntityUse, SketchGeometry, SketchGeometryDefinition, SketchLocus, SketchNativeOperand,
    SketchOffsetPair, SketchPatternDirection, SketchPatternDistance, SketchPatternInstance,
    SketchPlacement, SketchPolygon, SketchProfiles, SketchRectangularPattern, SketchSameCoordinate,
    SketchTextHorizontalAlignment, SketchTextVerticalAlignment, SpatialSketch,
    SpatialSketchConstraint, SpatialSketchConstraintDefinition,
    SpatialSketchConstraintDefinitionInput, SpatialSketchEntity, SpatialSketchEntityPair,
    SpatialSketchEntityUse, SpatialSketchGeometry, SpatialSketchGeometryDefinition,
    SpatialSketchNurbsCurve, SpatialSketchProfile,
};
use cadmpeg_ir::units::FinitePoint2;

use crate::design::sketches as read;
use crate::records::sketch_geometry::SketchText;

/// Copy `sketches` into the arenas of `model`.
pub(crate) fn fill(sketches: &read::Sketches, model: &mut Model) {
    model.sketches = sketches.planar.iter().filter_map(sketch).collect();
    model.sketch_entities = sketches.entities.iter().filter_map(entity).collect();
    model.sketch_constraints = sketches.constraints.iter().filter_map(constraint).collect();
    model.spatial_sketches = sketches.spatial.iter().filter_map(spatial_sketch).collect();
    model.spatial_sketch_entities = sketches
        .spatial_entities
        .iter()
        .filter_map(spatial_entity)
        .collect();
    model.spatial_sketch_constraints = sketches
        .spatial_constraints
        .iter()
        .filter_map(spatial_constraint)
        .collect();
}

fn sketch(sketch: &read::Sketch) -> Option<Sketch> {
    let read::SketchFrame {
        origin,
        normal,
        u_axis,
    } = sketch.frame;
    Some(Sketch {
        id: sketch.id.clone(),
        name: sketch.name.clone(),
        configuration: None,
        visible: sketch.visible,
        placement: SketchPlacement::try_resolved(origin.get(), normal.get(), u_axis.get()).ok()?,
        profiles: SketchProfiles::try_from(
            sketch
                .profiles
                .iter()
                .map(|profile| {
                    profile
                        .iter()
                        .map(|usage| SketchEntityUse {
                            entity: usage.entity.clone(),
                            reversed: usage.reversed,
                        })
                        .collect()
                })
                .collect::<Vec<Vec<_>>>(),
        )
        .ok()?,
        native_ref: sketch.native_ref.clone(),
    })
}

fn entity(entity: &read::SketchEntity) -> Option<SketchEntity> {
    let geometry = match &entity.geometry {
        read::SketchGeometry::Curve(curve) => curve_geometry(curve)?,
        read::SketchGeometry::Text(text) => text_geometry(text)?,
    };
    Some(
        SketchEntity::new(entity.id().clone(), entity.sketch.clone(), geometry)
            .with_construction(entity.construction)
            .with_native_ref(entity.native_ref.clone()),
    )
}

fn curve_geometry(curve: &PlanarCurve) -> Option<SketchGeometry> {
    use SketchGeometryDefinition as Definition;
    Some(SketchGeometry::from_admitted_definition(match curve {
        PlanarCurve::Point(position) => Definition::Point {
            position: *position,
        },
        PlanarCurve::Line { start, end } => Definition::Line {
            start: *start,
            end: *end,
        },
        PlanarCurve::Circle { center, radius } => Definition::Circle {
            center: *center,
            radius: *radius,
        },
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => Definition::Arc {
            center: *center,
            radius: *radius,
            start_angle: *start,
            end_angle: *end,
        },
        PlanarCurve::Nurbs(curve) => return Some(SketchGeometry::nurbs(curve.clone())),
        _ => return None,
    }))
}

pub(crate) fn text_geometry(text: &SketchText) -> Option<SketchGeometry> {
    let alignment = text.alignment();
    SketchGeometry::from_parts(SketchGeometryDefinition::<FinitePoint2, _, _, _>::Text {
        text: NonBlankString::new(text.text.clone())?,
        font_family: NonBlankString::new(text.font_family.clone())?,
        font_weight: text.font_weight.try_into().ok()?,
        height: text.height,
        width_factor: text
            .width_factor()
            .and_then(|factor| PositiveReal::try_from(factor).ok()),
        placement: text.placement(),
        horizontal_alignment: alignment.map(|alignment| match alignment.horizontal {
            1 => SketchTextHorizontalAlignment::Left,
            2 => SketchTextHorizontalAlignment::Right,
            3 => SketchTextHorizontalAlignment::Center,
            code => SketchTextHorizontalAlignment::Native(code),
        }),
        vertical_alignment: alignment.map(|alignment| match alignment.vertical {
            1 => SketchTextVerticalAlignment::Top,
            2 => SketchTextVerticalAlignment::Bottom,
            3 => SketchTextVerticalAlignment::Middle,
            code => SketchTextVerticalAlignment::Native(code),
        }),
    })
    .ok()
}

fn constraint(constraint: &read::SketchConstraint) -> Option<SketchConstraint> {
    Some(SketchConstraint {
        id: constraint.id.clone(),
        sketch: constraint.sketch.clone(),
        definition: definition(&constraint.definition)?,
        name: None,
        driving: constraint.driving,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: constraint.native_ref.clone(),
    })
}

fn locus(locus: &read::SketchLocus) -> SketchLocus {
    match locus.clone() {
        read::SketchLocus::Entity(id) => SketchLocus::Entity(id),
        read::SketchLocus::Start(id) => SketchLocus::Start(id),
        read::SketchLocus::End(id) => SketchLocus::End(id),
        read::SketchLocus::Center(id) => SketchLocus::Center(id),
    }
}

fn offset_parameter(parameter: &read::OffsetParameter) -> OffsetParameter {
    OffsetParameter {
        id: parameter.id.clone(),
        negated: parameter.negated,
    }
}

fn operand(operand: &read::SketchNativeOperand) -> SketchNativeOperand {
    SketchNativeOperand {
        native_kind: operand.native_kind.clone(),
        field: operand.field.as_ref().map(|field| NativeOperandField {
            name: field.name.clone(),
            role: field.role,
        }),
        object_index: operand.object_index,
        native_ref: operand.native_ref.clone(),
    }
}

fn direction(direction: &read::SketchPatternDirection) -> Option<SketchPatternDirection> {
    SketchPatternDirection::new(
        direction.direction.get(),
        direction.spacing,
        direction.distance.clone().map(|distance| match distance {
            read::SketchPatternDistance::Spacing { parameter } => {
                SketchPatternDistance::Spacing { parameter }
            }
            read::SketchPatternDistance::Span { parameter } => {
                SketchPatternDistance::Span { parameter }
            }
        }),
        direction.count_parameter.clone(),
    )
}

fn definition(definition: &read::SketchConstraintDefinition) -> Option<SketchConstraintDefinition> {
    use read::SketchConstraintDefinition as Read;
    use SketchConstraintDefinitionInput as Arena;
    SketchConstraintDefinition::try_from(match definition.clone() {
        Read::Coincident { entities } => Arena::Coincident { entities },
        Read::CoincidentLoci { loci } => Arena::CoincidentLoci {
            loci: loci.iter().map(locus).collect(),
        },
        Read::Midpoint { point, entity } => Arena::Midpoint {
            point: locus(&point),
            entity,
        },
        Read::Concentric { first, second } => Arena::Concentric { first, second },
        Read::Coradial { first, second } => Arena::Coradial { first, second },
        Read::Collinear { first, second } => Arena::Collinear { first, second },
        Read::Symmetric {
            first,
            second,
            axis,
        } => Arena::Symmetric {
            first: locus(&first),
            second: locus(&second),
            axis,
        },
        Read::Horizontal { entity } => Arena::Horizontal { entity },
        Read::Vertical { entity } => Arena::Vertical { entity },
        Read::SameCoordinate {
            first,
            second,
            axis,
        } => Arena::SameCoordinate {
            relation: SketchSameCoordinate::try_new(
                locus(&first),
                locus(&second),
                match axis {
                    read::SketchAxis::Horizontal => SketchCoordinateAxis::V,
                    read::SketchAxis::Vertical => SketchCoordinateAxis::U,
                },
            )
            .ok()?,
        },
        Read::Parallel { first, second } => Arena::Parallel { first, second },
        Read::Perpendicular { first, second } => Arena::Perpendicular { first, second },
        Read::Tangent { first, second } => Arena::Tangent { first, second },
        Read::Curvature { first, second } => Arena::Curvature { first, second },
        Read::Equal { first, second } => Arena::Equal { first, second },
        Read::Polygon { entities } => Arena::Polygon {
            polygon: SketchPolygon::try_new(entities).ok()?,
        },
        Read::SplineGroup { entities } => Arena::SplineGroup { entities },
        Read::RectangularPattern { pattern } => Arena::RectangularPattern {
            pattern: SketchRectangularPattern::new(
                [
                    direction(&pattern.directions[0])?,
                    direction(&pattern.directions[1])?,
                ],
                pattern
                    .rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|entities| SketchPatternInstance { entities })
                            .collect()
                    })
                    .collect(),
            )?,
        },
        Read::CircularPattern { pattern } => Arena::CircularPattern {
            pattern: SketchCircularPattern::new(
                pattern.center,
                pattern.angle,
                pattern.angle_parameter,
                pattern.count_parameter,
                pattern.seed,
                pattern
                    .instances
                    .into_iter()
                    .map(|instance| SketchCircularPatternInstance {
                        angle: instance.angle,
                        entities: instance.entities,
                    })
                    .collect(),
            )?,
        },
        Read::TextFrame { text, frame } => Arena::TextFrame { text, frame },
        Read::TextPath {
            text,
            path,
            glyph_transforms,
        } => Arena::TextPath {
            text,
            path,
            glyph_transforms,
        },
        Read::Offset {
            pairs,
            distance,
            parameter,
        } => Arena::Offset {
            pairs: pairs
                .into_iter()
                .map(|pair| SketchOffsetPair {
                    source: pair.source,
                    result: pair.result,
                    source_reversed: pair.source_reversed,
                })
                .collect(),
            distance,
            parameter: parameter.as_ref().map(offset_parameter),
        },
        Read::Distance {
            entities,
            parameter,
        } => Arena::Distance {
            entities,
            parameter,
        },
        Read::LinearDiameter {
            entities,
            parameter,
        } => Arena::Distance {
            entities: entities.into(),
            parameter,
        },
        Read::DistanceLoci {
            first,
            second,
            parameter,
        } => Arena::DistanceLoci {
            first: locus(&first),
            second: locus(&second),
            parameter,
        },
        Read::HorizontalDistance {
            first,
            second,
            parameter,
        } => Arena::HorizontalDistance {
            first: locus(&first),
            second: locus(&second),
            parameter,
        },
        Read::VerticalDistance {
            first,
            second,
            parameter,
        } => Arena::VerticalDistance {
            first: locus(&first),
            second: locus(&second),
            parameter,
        },
        Read::RepeatedDistance {
            measurements,
            parameter,
        } => Arena::RepeatedDistance {
            measurements: measurements
                .iter()
                .map(|measurement| {
                    let [first, second] = measurement.loci().map(locus);
                    match measurement {
                        read::SketchDistanceMeasurement::Distance { .. } => {
                            SketchDistanceMeasurement::Distance { first, second }
                        }
                        read::SketchDistanceMeasurement::Horizontal { .. } => {
                            SketchDistanceMeasurement::Horizontal { first, second }
                        }
                        read::SketchDistanceMeasurement::Vertical { .. } => {
                            SketchDistanceMeasurement::Vertical { first, second }
                        }
                    }
                })
                .collect(),
            parameter,
        },
        Read::RepeatedLength {
            entities,
            parameter,
        } => Arena::RepeatedLength {
            entities,
            parameter,
        },
        Read::ParallelLineSetDistance {
            first,
            second,
            parameter,
        } => Arena::ParallelLineSetDistance {
            first,
            second,
            parameter,
        },
        Read::Angle {
            first,
            second,
            parameter,
        } => Arena::Angle {
            first,
            second,
            parameter,
        },
        Read::AngleToAxis {
            entity,
            axis,
            parameter,
        } => Arena::AngleToAxis {
            entity,
            axis: match axis {
                read::SketchAxis::Horizontal => SketchAxis::Horizontal,
                read::SketchAxis::Vertical => SketchAxis::Vertical,
            },
            parameter,
        },
        Read::Radius { entity, parameter } => Arena::Radius { entity, parameter },
        Read::RepeatedRadius {
            entities,
            parameter,
        } => Arena::RepeatedRadius {
            entities,
            parameter,
        },
        Read::Diameter { entity, parameter } => Arena::Diameter { entity, parameter },
        Read::RepeatedDiameter {
            entities,
            parameter,
        } => Arena::RepeatedDiameter {
            entities,
            parameter,
        },
        Read::Native {
            native_kind,
            native_state,
            native_properties,
            entities,
            parameter,
            operands,
        } => Arena::Native {
            native_kind,
            native_state,
            native_flags: None,
            native_properties,
            entities,
            parameter,
            operands: operands.iter().map(operand).collect(),
        },
    })
    .ok()
}

fn spatial_sketch(sketch: &read::SpatialSketch) -> Option<SpatialSketch> {
    Some(SpatialSketch {
        id: sketch.id.clone(),
        name: sketch.name.clone(),
        configuration: None,
        visible: sketch.visible,
        profiles: sketch
            .profiles
            .iter()
            .map(|profile| {
                SpatialSketchProfile::from_parts(
                    profile.origin,
                    profile.normal,
                    profile.u_axis,
                    profile
                        .boundary
                        .iter()
                        .map(|usage| SpatialSketchEntityUse {
                            entity: usage.entity.clone(),
                            reversed: usage.reversed,
                        })
                        .collect(),
                )
                .ok()
            })
            .collect::<Option<Vec<_>>>()?,
        native_ref: sketch.native_ref.clone(),
    })
}

fn spatial_entity(entity: &read::SpatialSketchEntity) -> Option<SpatialSketchEntity> {
    use SpatialSketchGeometryDefinition as Arena;
    let geometry = SpatialSketchGeometry::try_from(match entity.geometry.clone() {
        read::SpatialSketchGeometry::Point { position } => Arena::Point {
            position: position.get(),
        },
        read::SpatialSketchGeometry::Line { start, end } => Arena::Line {
            start: start.get(),
            end: end.get(),
        },
        read::SpatialSketchGeometry::Circle {
            center,
            normal,
            reference_direction,
            radius,
        } => Arena::Circle {
            center: center.get(),
            normal: *normal.as_raw(),
            reference_direction: *reference_direction.as_raw(),
            radius: Length::from(radius),
        },
        read::SpatialSketchGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => Arena::Arc {
            center: center.get(),
            normal: *normal.as_raw(),
            reference_direction: *reference_direction.as_raw(),
            radius: Length::from(radius),
            start_angle,
            end_angle,
        },
        read::SpatialSketchGeometry::Nurbs { curve } => Arena::Nurbs {
            curve: SpatialSketchNurbsCurve::try_from(curve).ok()?,
        },
        read::SpatialSketchGeometry::NurbsSurface { surface } => Arena::NurbsSurface { surface },
    })
    .ok()?;
    Some(
        SpatialSketchEntity::new(entity.id().clone(), entity.sketch.clone(), geometry)
            .with_native_ref(entity.native_ref.clone()),
    )
}

fn spatial_constraint(
    constraint: &read::SpatialSketchConstraint,
) -> Option<SpatialSketchConstraint> {
    Some(SpatialSketchConstraint {
        id: constraint.id.clone(),
        sketch: constraint.sketch.clone(),
        definition: spatial_definition(&constraint.definition)?,
        native_ref: constraint.native_ref.clone(),
    })
}

fn spatial_definition(
    definition: &read::SpatialSketchConstraintDefinition,
) -> Option<SpatialSketchConstraintDefinition> {
    use read::SpatialSketchConstraintDefinition as Read;
    use SpatialSketchConstraintDefinitionInput as Arena;
    SpatialSketchConstraintDefinition::try_from(match definition.clone() {
        Read::Coincident { first, second } => Arena::Coincident { first, second },
        Read::Symmetric {
            first,
            second,
            axis,
        } => Arena::Symmetric {
            first,
            second,
            axis,
        },
        Read::PointOnSurface { point, surface } => Arena::PointOnSurface { point, surface },
        Read::Midpoint { point, entity } => Arena::Midpoint { point, entity },
        Read::Tangent { first, second } => Arena::Tangent { first, second },
        Read::ParallelToDirection { entity, direction } => Arena::ParallelToDirection {
            entity,
            direction: *direction.as_raw(),
        },
        Read::SplineGroup { entities } => Arena::SplineGroup { entities },
        Read::Offset {
            sources,
            results,
            normal,
            distance,
            parameter,
        } => Arena::Offset {
            sources,
            results,
            normal: *normal.as_raw(),
            distance: Length::from(distance),
            parameter: parameter.as_ref().map(offset_parameter),
        },
        Read::PointDistance {
            first,
            second,
            parameter,
        } => Arena::PointDistance {
            first,
            second,
            parameter,
        },
        Read::PointLineDistance {
            point,
            line,
            parameter,
        } => Arena::PointLineDistance {
            point,
            line,
            parameter,
        },
        Read::LineLength { entity, parameter } => Arena::LineLength { entity, parameter },
        Read::Radial { .. } => return None,
        Read::RepeatedLineLength {
            entities,
            parameter,
        } => Arena::RepeatedLineLength {
            entities,
            parameter,
        },
        Read::ParallelLineDistance {
            first,
            second,
            parameter,
        } => Arena::ParallelLineDistance {
            first,
            second,
            parameter,
        },
        Read::RepeatedParallelLineDistance { pairs, parameter } => {
            Arena::RepeatedParallelLineDistance {
                pairs: pairs
                    .into_iter()
                    .map(|pair| SpatialSketchEntityPair {
                        first: pair.first,
                        second: pair.second,
                    })
                    .collect(),
                parameter,
            }
        }
        Read::ParallelLineSetDistance {
            first,
            second,
            parameter,
        } => Arena::ParallelLineSetDistance {
            first,
            second,
            parameter,
        },
        Read::Native {
            native_kind,
            native_state,
            parameter,
            operands,
        } => Arena::Native {
            native_kind,
            native_state,
            parameter,
            operands: operands.iter().map(operand).collect(),
        },
    })
    .ok()
}
