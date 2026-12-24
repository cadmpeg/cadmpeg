// SPDX-License-Identifier: Apache-2.0
//! The walk over patterns, template instances, and body operations (§6.5).

use cadmpeg_core::CodecError;

use crate::design::ops::body::{
    BodyMate, Combine, DeleteBodies, DeleteFaces, Extract, Flex, Graft, InstanceChange,
    InstanceOverride, Kept, MoveFaces, Pattern, PatternInstances, PatternSeeds, ReplaceFaces,
    ReverseBodies, ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TemplateInput,
    TemplateInstance, TransformBodies, TransformStep, Transformation,
};

use super::{Visit, Walk};

normalize_fields! {
    struct BodyMate { connectors, kind, alignment: _ }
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
    enum InstanceChange { Varied { parameters }, Skipped }
    struct InstanceOverride { index: _, change }
    enum Kept<S> where S { Pieces { keep, remove }, All { form: _ }, Side { side: _ }, Native(_) }
    struct MoveFaces { faces, transformation, native_options, source_settings }
    struct Pattern { seeds, layout, instances, native_options, source_settings }
    enum PatternInstances { Implicit(f0), Members(_) }
    enum PatternSeeds { Features { features, method: _ }, Faces(f0), Bodies { bodies, join: _ } }
    struct ReplaceFaces { faces, replacement, native_options, source_settings }
    struct ReverseBodies { bodies, native_options, source_settings }
    enum ScaleFactors { PerAxis { factors: _, frame }, Uniform(_) }
    struct Split { mode, native_options, source_settings }
    enum SplitMethod {
        Project(f0),
        Intersect,
    }
    enum SplitMode { ByTools { targets, tools, method, kept }, Mutual { elements, kept } }
    enum SplitTool { Plane(f0), Geometry { tools, extend: _ }, Silhouette(f0) }
    struct TemplateInput { role: _, reference }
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
    struct Transformation { steps, resolved: _ }
}
