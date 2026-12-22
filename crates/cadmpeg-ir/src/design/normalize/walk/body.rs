// SPDX-License-Identifier: Apache-2.0
//! The walk over patterns, template instances, and body operations (§6.5).

use cadmpeg_core::CodecError;

use crate::design::ops::body::{
    BodyMate, Combine, DeleteBodies, DeleteFaces, Extract, Flex, Graft, InstanceChange,
    InstanceOverride, Kept, MoveFaces, Pattern, PatternInstances, PatternSeeds, ReplaceFaces,
    ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TemplateInput, TemplateInstance,
    TransformBodies, TransformStep, Transformation,
};

use super::{Visit, Walk};

impl Walk for BodyMate {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            connectors,
            kind,
            alignment: _,
        } = self;
        connectors.walk(into)?;
        kind.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct Combine {
        target,
        tools,
        op: _,
        tools_after: _,
        new_component: _,
        native_options,
        source_settings,
    }
    struct DeleteBodies { bodies, retain: _, native_options, source_settings }
    struct DeleteFaces { faces, heal: _, native_options, source_settings }
    struct Extract { source, reversed: _, native_options, source_settings }
    struct Flex { bodies, frame, trims: _, kind: _, native_options, source_settings }
    struct Graft { body, sheet, flip: _, simplify: _, native_options, source_settings }
}

impl Walk for InstanceChange {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Varied { parameters } => parameters.walk(into),
            Self::Skipped => Ok(()),
        }
    }
}

impl Walk for InstanceOverride {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { index: _, change } = self;
        change.walk(into)?;
        Ok(())
    }
}

impl<S> Walk for Kept<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Pieces { keep, remove } => {
                keep.walk(into)?;
                remove.walk(into)?;
                Ok(())
            }
            Self::All { form: _ } | Self::Side { side: _ } | Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct MoveFaces { faces, transformation, native_options, source_settings }
    struct Pattern { seeds, layout, instances, native_options, source_settings }
}

impl Walk for PatternInstances {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Implicit(f0) => f0.walk(into),
            Self::Members(_) => Ok(()),
        }
    }
}

impl Walk for PatternSeeds {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Features {
                features,
                method: _,
            } => features.walk(into),
            Self::Faces(f0) => f0.walk(into),
            Self::Bodies { bodies, join: _ } => bodies.walk(into),
        }
    }
}

normalize_fields! {
    struct ReplaceFaces { faces, replacement, native_options, source_settings }
}

impl Walk for ScaleFactors {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::PerAxis { factors: _, frame } => frame.walk(into),
            Self::Uniform(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Split { mode, native_options, source_settings }
    enum SplitMethod {
        Project(f0),
        Intersect,
    }
}

impl Walk for SplitMode {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::ByTools {
                targets,
                tools,
                method,
                kept,
            } => {
                targets.walk(into)?;
                tools.walk(into)?;
                method.walk(into)?;
                kept.walk(into)?;
                Ok(())
            }
            Self::Mutual { elements, kept } => {
                elements.walk(into)?;
                kept.walk(into)?;
                Ok(())
            }
        }
    }
}

impl Walk for SplitTool {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Plane(f0) => f0.walk(into),
            Self::Geometry { tools, extend: _ } => tools.walk(into),
            Self::Silhouette(f0) => f0.walk(into),
        }
    }
}

impl Walk for TemplateInput {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { role: _, reference } = self;
        reference.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct TemplateInstance {
        template: _,
        inputs,
        parameters: _,
        members: _,
        native_options,
        source_settings,
    }
    struct TransformBodies { bodies, transformation, mode: _, native_options, source_settings }
    enum TransformStep {
        Translate { direction, distance: _ },
        Components { frame, delta: _ },
        PointToPoint { from, to },
        Rotate { axis, angle: _ },
        FrameToFrame { from, to },
        Scale { center, factors },
        Constrained { mates },
        Fixed(_),
        Native(_),
    }
}

impl Walk for Transformation {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { steps, resolved: _ } = self;
        steps.walk(into)?;
        Ok(())
    }
}
