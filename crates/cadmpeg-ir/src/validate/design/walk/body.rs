// SPDX-License-Identifier: Apache-2.0
//! The walk over patterns, template instances, and body operations (§6.5).

use cadmpeg_core::CodecError;

use crate::design::ops::body::{
    BodyMate, Combine, DeleteBodies, DeleteFaces, Extract, Flex, FlexKind, Graft, Heal,
    InstanceChange, InstanceOverride, Kept, MoveFaces, NewComponent, Pattern, PatternInstances,
    PatternMember, PatternSeeds, ReplaceFaces, ReverseBodies, ScaleFactors, Split, SplitMethod,
    SplitMode, SplitTool, TemplateInput, TemplateInstance, TemplateParameter, TransformBodies,
    TransformMode, TransformStep, Transformation,
};

use super::{Collect, Walk};

collect_fields! {
    struct BodyMate { connectors, kind, alignment: _ }
    struct Combine {
        new_component,
        target,
        tools,
        native_options,
        source_settings,
        op: _,
        tools_after: _,
    }
    struct DeleteBodies { bodies, retain: _, native_options, source_settings }
    struct DeleteFaces { heal, faces, native_options, source_settings }
    struct Extract { source, reversed: _, native_options, source_settings }
    struct Flex { trims, kind, bodies, frame, native_options, source_settings }
    enum FlexKind {
        Bend { angle => "FlexKind::Bend.angle", radius },
        Twist { angle => "FlexKind::Twist.angle" },
        Taper { factor => "FlexKind::Taper.factor" },
        Stretch { distance => "FlexKind::Stretch.distance" },
        Native(_),
    }
    struct Graft { flip, simplify, body, sheet, native_options, source_settings }
    enum Heal { Fill { tangent }, Open, Extend, Native(_) }
}

impl Walk for InstanceChange {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Varied { parameters } => {
                for (parameter, expression) in parameters {
                    parameter.walk(into)?;
                    into.push_expression(
                        super::ExpressionPlace::Seed(parameter.as_str()),
                        expression,
                    );
                    expression.walk(into)?;
                }
                Ok(())
            }
            Self::Skipped => Ok(()),
        }
    }
}

collect_fields! {
    struct InstanceOverride { index: _, change }
    enum Kept<S> where S { Pieces { keep, remove }, All { form: _ }, Side { side: _ }, Native(_) }
    struct MoveFaces { faces, transformation, native_options, source_settings }
    struct Pattern { seeds, layout, instances, native_options, source_settings }
    enum PatternInstances { Implicit(f0), Members(f0) }
    enum PatternSeeds { Features { features, method: _ }, Faces(f0), Bodies { bodies, join: _ } }
    struct ReplaceFaces { faces, replacement, native_options, source_settings }
    struct ReverseBodies { bodies, native_options, source_settings }
}

impl Walk for ScaleFactors {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::PerAxis { factors, frame } => {
                factors.iter().try_for_each(|entry| {
                    into.operand(entry.as_ref(), "ScaleFactors::PerAxis.factors")
                })?;
                frame.walk(into)
            }
            Self::Uniform(f0) => f0.walk(into),
        }
    }
}

collect_fields! {
    struct Split { mode, native_options, source_settings }
    enum SplitMethod { Project(f0), Intersect }
    enum SplitMode { ByTools { targets, tools, method, kept }, Mutual { elements, kept } }
    enum SplitTool { Plane(f0), Geometry { tools, extend: _ }, Silhouette(f0) }
    struct TemplateInput { role: _, reference }
    struct TemplateInstance {
        parameters,
        members,
        inputs,
        native_options,
        source_settings,
        template: _,
    }
    struct TransformBodies { mode, bodies, transformation, native_options, source_settings }
    enum TransformMode { Copy { count => "TransformMode::Copy.count", divisions }, Move }
}

impl Walk for TransformStep {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Translate {
                direction,
                distance,
            } => {
                into.operand(distance.as_ref(), "TransformStep::Translate.distance")?;
                direction.walk(into)
            }
            Self::Components { frame, delta } => {
                delta.iter().try_for_each(|entry| {
                    into.operand(entry.as_ref(), "TransformStep::Components.delta")
                })?;
                frame.walk(into)
            }
            Self::PointToPoint { from, to } => {
                from.walk(into)?;
                to.walk(into)?;
                Ok(())
            }
            Self::Rotate { axis, angle } => {
                into.operand(angle.as_ref(), "TransformStep::Rotate.angle")?;
                axis.walk(into)
            }
            Self::FrameToFrame { from, to } => {
                from.walk(into)?;
                to.walk(into)?;
                Ok(())
            }
            Self::Scale { center, factors } => {
                center.walk(into)?;
                into.operand(factors.as_ref(), "TransformStep::Scale.factors")?;
                Ok(())
            }
            Self::Constrained { mates } => mates.walk(into),
            Self::Fixed(_) | Self::Native(_) => Ok(()),
        }
    }
}

collect_fields! {
    struct Transformation { steps, resolved: _ }
    struct NewComponent { occurrence }
    struct PatternMember { index: _, features }
    struct TemplateParameter { role: _, parameter }
}
