// SPDX-License-Identifier: Apache-2.0
//! The design features of CSG items, filed under the scope of the product
//! definition whose shape representation lists them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, FrameAxis, FrameValue, PostStep,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::{Limit, RadialDimension, Span, ToolDisposition};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeOrigin, Primitive, PrimitiveShape, Revolve,
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, NativeOptions, SolidOutput};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::transform::Transform;

use super::frame::Frame;
use super::{CsgData, Item, Operator, Shape};
use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::Exchange;

pub(in crate::reader) fn attach(
    csg: &CsgData,
    exchange: &Exchange,
    definitions_by_shape: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut scoped = BTreeMap::<u64, (ProductDefinitionId, Vec<u64>)>::new();
    let mut placed = BTreeMap::<u64, u64>::new();
    let mut shared = BTreeMap::<u64, Vec<u64>>::new();
    for (_, record) in exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let reference = |index: usize| {
            super::super::named_parameter(record, "SHAPE_DEFINITION_REPRESENTATION", index)
                .and_then(super::super::ValueExt::reference)
        };
        let (Some(shape), Some(representation)) = (reference(0), reference(1)) else {
            continue;
        };
        let (Some(definition), Some(members)) = (
            definitions_by_shape.get(&shape),
            csg.representations.get(&representation),
        ) else {
            continue;
        };
        let Some(definition_step) = super::super::step_instance_id(definition.as_str()) else {
            continue;
        };
        let entry = scoped
            .entry(definition_step)
            .or_insert_with(|| (definition.clone(), Vec::new()));
        for &member in members {
            match placed.get(&member).copied() {
                None => {
                    placed.insert(member, definition_step);
                    entry.1.push(member);
                }
                Some(owner) if owner != definition_step => {
                    shared.entry(definition_step).or_default().push(member);
                }
                Some(_) => {}
            }
        }
    }
    for (definition_step, skipped) in shared {
        losses.push(StepLossCode::CsgDesignUnscoped.note(format!(
            "product definition #{definition_step} shares {} CSG item(s) already filed under another definition; each feature belongs to one scope only",
            skipped.len()
        )));
    }
    let unscoped = csg
        .items
        .keys()
        .filter(|item| !placed.contains_key(item))
        .count();
    if unscoped > 0 {
        losses.push(StepLossCode::CsgDesignUnscoped.note(format!(
            "{unscoped} CSG item(s) belong to no product definition's shape representation; \
             their design features were not filed"
        )));
    }
    for (definition_step, (definition, members)) in scoped {
        if members.is_empty() {
            continue;
        }
        let container = ContainerId::from(ids::design(kind!("container"), definition_step));
        let mut container_members = BTreeSet::new();
        let mut current = Vec::new();
        let mut csg_bodies = BTreeSet::new();
        for &member in &members {
            let item = &csg.items[&member];
            let feature = feature_id(member);
            ir.design.features.push(Feature {
                name: item.name.clone(),
                placement: swept_placement(item),
                ..Feature::new(
                    feature.clone(),
                    FeatureDefinition::new(operation(item, csg)),
                )
            });
            container_members.insert(Member::Feature(feature.clone()));
            if let Some(body) = csg.bodies.get(&member) {
                csg_bodies.insert(body.clone());
                current.push(state(Member::Feature(feature), vec![body.clone()]));
            }
        }
        let others: Vec<_> = ir
            .model
            .product_definitions
            .iter()
            .find(|candidate| candidate.id == definition)
            .map(|candidate| {
                candidate
                    .bodies
                    .iter()
                    .filter(|body| !csg_bodies.contains(*body))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if !others.is_empty() {
            let stored = FeatureId::from(ids::design(
                kind!("feature"),
                crate::ids::key_word!("stored").dash(definition_step),
            ));
            ir.design.features.push(Feature::new(
                stored.clone(),
                FeatureDefinition::new(FeatureOperation::Stored {
                    bodies: Some(others.clone()),
                    tessellations: Vec::new(),
                    origin: StoredOrigin::Base {},
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                }),
            ));
            container_members.insert(Member::Feature(stored.clone()));
            current.push(state(Member::Feature(stored), others));
        }
        ir.design.containers.push(Container::Unordered {
            name: None,
            id: container.clone(),
            kind: UnorderedKind::Group,
            members: container_members,
        });
        ir.design.scopes.push(DesignScope {
            roots: vec![container],
            current,
            ..DesignScope::new(definition)
        });
    }
    losses
}

fn swept_placement(item: &Item) -> Option<Box<Construction<kinds::Frame>>> {
    match (&item.shape, &item.orientation) {
        (Shape::Extruded { .. } | Shape::Revolved { .. }, Some(frame)) => {
            fixed_frame(frame, None).and_then(stated).map(Box::new)
        }
        _ => None,
    }
}

fn feature_id(item: u64) -> FeatureId {
    FeatureId::from(ids::design(kind!("feature"), item))
}

fn state(at: Member, bodies: Vec<cadmpeg_ir::ids::BodyId>) -> CurrentState {
    CurrentState {
        bodies,
        ..CurrentState::new(Position::After(at), EvaluationStatus::Current)
    }
}

fn literal<T>(value: Option<T>) -> Option<Dimension<T>> {
    value.map(Dimension::Literal)
}

fn new_solid() -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    }
}

fn operation(item: &Item, csg: &CsgData) -> FeatureOperation {
    typed_operation(item, csg).unwrap_or_else(|| FeatureOperation::Native {
        kind: native_kind(item.entity),
        marker: None,
        geometry: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

fn native_kind(entity: &str) -> CodecName {
    CodecName::new(&cadmpeg_ir::codec_id!("step"), &entity.to_ascii_lowercase())
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("step:csg"))
}

fn typed_operation(item: &Item, csg: &CsgData) -> Option<FeatureOperation> {
    let positive = |value: f64| PositiveLength::new(value);
    let primitive = |shape: PrimitiveShape, placement: Construction<kinds::Frame>| {
        FeatureOperation::Primitive(Box::new(Primitive {
            placement: stated(placement),
            ..Primitive::new(shape, new_solid())
        }))
    };
    let placed = match &item.shape {
        Shape::Extruded { .. } | Shape::Revolved { .. } | Shape::Boolean { .. } => {
            item.shape.clone()
        }
        _ => item.placed_shape(),
    };
    Some(match &placed {
        Shape::Block { frame, size } => primitive(
            PrimitiveShape::Box {
                size: [
                    Some(literal(positive(size[0]))?),
                    Some(literal(positive(size[1]))?),
                    Some(literal(positive(size[2]))?),
                ],
            },
            fixed_frame(frame, None)?,
        ),
        Shape::Wedge { frame, size, ltx } => {
            let length = |value: f64| literal(Length::new(value));
            primitive(
                PrimitiveShape::Wedge {
                    y: [Some(length(0.0)?), Some(length(size[1])?)],
                    base: [
                        Some(length(0.0)?),
                        Some(length(size[0])?),
                        Some(length(0.0)?),
                        Some(length(size[2])?),
                    ],
                    top: [
                        Some(length(0.0)?),
                        Some(length(*ltx)?),
                        Some(length(0.0)?),
                        Some(length(size[2])?),
                    ],
                },
                fixed_frame(frame, None)?,
            )
        }
        Shape::Cylinder {
            frame,
            radius,
            height,
        } => primitive(
            PrimitiveShape::Cylinder {
                radius: Some(RadialDimension::Radius(literal(positive(*radius))?)),
                height: Some(literal(positive(*height))?),
                angle: None,
            },
            fixed_frame(frame, None)?,
        ),
        Shape::Cone {
            radii,
            height,
            source,
            ..
        } => primitive(
            PrimitiveShape::Cone {
                radii: [
                    Some(RadialDimension::Radius(literal(NonNegativeLength::new(
                        radii[0],
                    ))?)),
                    Some(RadialDimension::Radius(literal(NonNegativeLength::new(
                        radii[1],
                    ))?)),
                ],
                height: Some(literal(positive(*height))?),
                angle: None,
            },
            fixed_frame(source, Some(-*height))?,
        ),
        Shape::Sphere { frame, radius } => primitive(
            PrimitiveShape::Sphere {
                radius: Some(RadialDimension::Radius(literal(positive(*radius))?)),
                latitudes: None,
                longitude: None,
            },
            fixed_frame(frame, None)?,
        ),
        Shape::Torus {
            frame,
            major,
            minor,
        } => primitive(
            PrimitiveShape::Torus {
                radii: [
                    Some(RadialDimension::Radius(literal(positive(*major))?)),
                    Some(RadialDimension::Radius(literal(positive(*minor))?)),
                ],
                latitudes: None,
                longitude: None,
            },
            fixed_frame(frame, None)?,
        ),
        Shape::Ellipsoid { frame, semi_axes } => primitive(
            PrimitiveShape::Ellipsoid {
                radii: [
                    Some(literal(positive(semi_axes[0]))?),
                    Some(literal(positive(semi_axes[1]))?),
                    Some(literal(positive(semi_axes[2]))?),
                ],
                latitudes: None,
                longitude: None,
            },
            fixed_frame(frame, None)?,
        ),
        Shape::Extruded {
            area,
            direction,
            depth,
            ..
        } => FeatureOperation::Extrude(Box::new(Extrude {
            direction: Some(ExtrudeDirection::Along {
                direction: Box::new(fixed_direction(*direction)?),
                lengths_along_normal: Some(Dimension::Literal(false)),
            }),
            origin: Some(ExtrudeOrigin::ProfilePlane),
            span: Some(Span::one_side(Limit::Amount(literal(Length::new(*depth))?))),
            ..Extrude::new(profile_pick(*area), new_solid())
        })),
        Shape::Revolved {
            area, axis, angle, ..
        } => FeatureOperation::Revolve(Box::new(Revolve {
            axis: Some(fixed_axis(axis)?),
            span: Some(Span::one_side(Limit::Amount(literal(Angle::new(*angle))?))),
            ..Revolve::new(profile_pick(*area), new_solid())
        })),
        Shape::Boolean { operator, operands } => FeatureOperation::Combine(Box::new(Combine {
            target: Some(operand_pick(operands[0], csg)),
            op: Some(match operator {
                Operator::Union => BooleanOp::Join,
                Operator::Intersection => BooleanOp::Intersect,
                Operator::Difference => BooleanOp::Cut,
            }),
            tools_after: Some(ToolDisposition::Consumed),
            ..Combine::new(operand_pick(operands[1], csg))
        })),
    })
}

fn single<O: MemberOrder>(at: Anchor, pick: Picked) -> Selection<O> {
    let picks = Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named);
    Selection::new(at, picks)
}

fn step_name(id: u64) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("step"),
        value: NativeNameValue::Text(cadmpeg_core::nonblank_literal!("#{id}")),
    }
}

fn profile_pick<O: MemberOrder>(area: u64) -> Selection<O> {
    single(
        Anchor::Current,
        Picked {
            native: Some(step_name(area)),
            ..Picked::new(PickTarget::Native { within: None })
        },
    )
}

fn operand_pick<O: MemberOrder>(operand: u64, csg: &CsgData) -> Selection<O> {
    if csg.items.contains_key(&operand) {
        let feature = feature_id(operand);
        return single(
            Anchor::Pinned(Position::After(Member::Feature(feature.clone()))),
            Picked::new(PickTarget::FeatureResult(feature)),
        );
    }
    single(
        Anchor::Current,
        Picked {
            native: Some(step_name(operand)),
            ..Picked::new(PickTarget::Native { within: None })
        },
    )
}

fn unit(vector: Vector3) -> Option<UnitVector3> {
    UnitVector3::new(vector)
}

fn point(frame: &Frame) -> Option<FinitePoint3> {
    FinitePoint3::new(frame.origin)
}

fn transform(frame: &Frame) -> Option<Transform> {
    let o = frame.origin;
    let (x, y, z) = (frame.x, frame.y, frame.z);
    Transform::affine([
        [x.x, y.x, z.x, o.x],
        [x.y, y.y, z.y, o.y],
        [x.z, y.z, z.z, o.z],
    ])
}

fn fixed_frame(frame: &Frame, shift: Option<f64>) -> Option<Construction<kinds::Frame>> {
    let mut after = vec![PostStep::Fixed(transform(frame)?)];
    let mut resolved = *frame;
    if let Some(distance) = shift {
        after.push(PostStep::Translate {
            axis: FrameAxis::Z,
            distance: Dimension::Literal(Length::new(distance)?),
        });
        resolved = frame.shifted(distance);
    }
    Some(Construction {
        inputs: Vec::new(),
        after,
        solution: None,
        mode: None,
        resolved: Some(FrameValue {
            origin: point(&resolved)?,
            x_axis: unit(resolved.x)?,
            y_axis: unit(resolved.y)?,
            z_axis: unit(resolved.z)?,
        }),
        resolved_in: BTreeMap::new(),
    })
}

fn stated(placement: Construction<kinds::Frame>) -> Option<Construction<kinds::Frame>> {
    let identity = placement
        .resolved
        .as_ref()
        .is_some_and(FrameValue::is_identity);
    (!identity).then_some(placement)
}

fn fixed_axis(frame: &Frame) -> Option<Construction<kinds::Axis>> {
    Some(Construction {
        inputs: Vec::new(),
        after: vec![PostStep::Fixed(transform(frame)?)],
        solution: None,
        mode: None,
        resolved: Some(AxisValue {
            origin: point(frame)?,
            direction: unit(frame.z)?,
        }),
        resolved_in: BTreeMap::new(),
    })
}

fn fixed_direction(direction: Vector3) -> Option<Construction<kinds::Direction>> {
    let frame = Frame::about(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0), direction)?;
    Some(Construction {
        inputs: Vec::new(),
        after: vec![PostStep::Fixed(transform(&frame)?)],
        solution: None,
        mode: None,
        resolved: Some(unit(frame.z)?),
        resolved_in: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::loss::StepLossCode;
    use crate::test_support::exchange::decode_inline;
    use crate::test_support::has_loss;

    #[test]
    fn shared_csg_representation_reports_the_second_definition_unscoped() {
        let decoded = decode_inline(
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
             #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
             #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n\
             #4=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #5=AXIS2_PLACEMENT_3D('',#4,$,$);\n\
             #6=BLOCK('cube',#5,10.,10.,10.);\n\
             #7=CSG_SHAPE_REPRESENTATION('csg',(#6),#3);\n\
             #10=APPLICATION_CONTEXT('mechanical design');\n\
             #11=PRODUCT_DEFINITION_CONTEXT('part definition',#10,'design');\n\
             #12=PRODUCT('P1','First','',());\n\
             #13=PRODUCT_DEFINITION_FORMATION('','',#12);\n\
             #14=PRODUCT_DEFINITION('first','',#13,#11);\n\
             #15=PRODUCT_DEFINITION_SHAPE('','',#14);\n\
             #16=SHAPE_DEFINITION_REPRESENTATION(#15,#7);\n\
             #22=PRODUCT('P2','Second','',());\n\
             #23=PRODUCT_DEFINITION_FORMATION('','',#22);\n\
             #24=PRODUCT_DEFINITION('second','',#23,#11);\n\
             #25=PRODUCT_DEFINITION_SHAPE('','',#24);\n\
             #26=SHAPE_DEFINITION_REPRESENTATION(#25,#7);",
        );
        assert_eq!(decoded.ir().design.scopes.len(), 1);
        assert!(has_loss(
            &decoded.report().losses,
            StepLossCode::CsgDesignUnscoped.kind(),
            &["#22", "shares 1 CSG item"],
        ));
    }
}
