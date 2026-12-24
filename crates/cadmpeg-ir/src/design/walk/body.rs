// SPDX-License-Identifier: Apache-2.0
//! The walk over patterns, template instances, and body operations (§6.5).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{ExpressionPlace, Visit, Walk};
use crate::design::ops::body::{
    BodyMate, Combine, DeleteBodies, DeleteFaces, Extract, Flex, FlexKind, Graft, Heal,
    InstanceChange, InstanceOverride, Kept, MoveFaces, NewComponent, Pattern, PatternInstances,
    PatternMember, PatternSeeds, ReplaceFaces, ReverseBodies, ScaleFactors, Split, SplitMethod,
    SplitMode, SplitTool, TemplateInput, TemplateInstance, TemplateParameter, TransformBodies,
    TransformMode, TransformStep, Transformation,
};

walk_fields! {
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
    struct InstanceOverride { index: _, change }
    enum Kept<S> where S { Pieces { keep, remove }, All { form: _ }, Side { side: _ }, Native(_) }
    struct MoveFaces { faces, transformation, native_options, source_settings }
    struct Pattern { seeds, layout, instances, native_options, source_settings }
    enum PatternInstances { Implicit(f0), Members(f0) }
    enum PatternSeeds { Features { features, method: _ }, Faces(f0), Bodies { bodies, join: _ } }
    struct ReplaceFaces { faces, replacement, native_options, source_settings }
    struct ReverseBodies { bodies, native_options, source_settings }
    enum ScaleFactors {
        PerAxis { factors => ["ScaleFactors::PerAxis.factors"], frame },
        Uniform(f0),
    }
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
    enum TransformStep {
        Translate { distance => "TransformStep::Translate.distance", direction },
        Components { delta => ["TransformStep::Components.delta"], frame },
        PointToPoint { from, to },
        Rotate { angle => "TransformStep::Rotate.angle", axis },
        FrameToFrame { from, to },
        Scale { center, factors => "TransformStep::Scale.factors" },
        Constrained { mates },
        Fixed(_),
        Native(_),
    }
    struct Transformation { steps, resolved: _ }
    struct NewComponent { occurrence }
    struct PatternMember { index: _, features }
    struct TemplateParameter { role: _, parameter }
}

impl Walk for InstanceChange {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        match self {
            Self::Varied { parameters } => {
                for (parameter, expression) in parameters {
                    parameter.walk(ctx, visit)?;
                    visit.expression(ExpressionPlace::Seed(parameter.as_str()), expression)?;
                    expression.walk(ctx, visit)?;
                }
                Ok(())
            }
            Self::Skipped => Ok(()),
        }
    }
}

walk_mut_fields! {
    enum InstanceChange { Varied { parameters }, Skipped }
}
