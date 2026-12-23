// SPDX-License-Identifier: Apache-2.0
//! The walk over surfacing, wireframe, forms, and meshes (§6.6).

use cadmpeg_core::CodecError;

use crate::design::ops::surface::{
    BoundaryFill, BridgeEnd, CircleMode, CombineOperand, CurveDefinition, CurveFeature,
    CurveOffset, EquationCoordinates, Extend, ExtendLimit, FaceReference, Form, Healing,
    ImplicitSection, ImplicitSweep, Knit, LineLength, LineMode, MeshFeature, MeshKind, Patch,
    PatchBounds, PatchEdge, ReduceTarget, SplineCurve, SplinePoint, TextCurve, TextPlacement,
    Unsew, UnsewFaces,
};

use super::{Collect, Walk};

collect_fields! {
    struct BoundaryFill {
        cap_planar,
        merge,
        tools,
        cells,
        boolean,
        native_options,
        source_settings,
        regions: _,
        tools_after: _,
    }
    struct BridgeEnd { tension, reversed, curve, at, continuity: _ }
    enum CircleMode {
        ThreeGuides { guides },
        TwoGuidesRadius { guides, radius => "CircleMode::TwoGuidesRadius.radius" },
        CenterAngles { center, reference, from: _, angles },
        CenterRadius { center, radius => "CircleMode::CenterRadius.radius" },
        TangentTwoGuides { passing, limit, surface },
        TangentGuideRadius {
            trim,
            passing,
            surface,
            radius => "CircleMode::TangentGuideRadius.radius",
        },
        TangentLimitRadius {
            limit,
            surface,
            radius => "CircleMode::TangentLimitRadius.radius",
            angles,
        },
        Native(_),
    }
    struct CombineOperand { curve, direction }
    enum CurveDefinition {
        Spline(f0),
        Helix(f0),
        Projection { source, onto, direction },
        Intersection { first, second },
        Bridge { ends },
        Text(f0),
        Constructed(f0),
        Corner { trim, arc },
        Polygon {
            sides => "CurveDefinition::Polygon.sides",
            circumradius => "CurveDefinition::Polygon.circumradius",
            placement,
        },
        Point(f0),
        Equation { frame, coordinates },
        Combined { nearest, first, second },
        Offset {
            curve,
            support,
            offset => "CurveDefinition::Offset.offset",
            measure: _,
            corner: _,
            smoothing: _,
        },
        Smoothed { max_deviation, tangency_threshold, curvature_ratio, curve, continuity: _ },
        Native(_),
    }
    struct CurveFeature { definition, native_options, source_settings }
    enum CurveOffset { Law(f0), Through(f0) }
    enum EquationCoordinates {
        Cartesian { x, y, z },
        Cylindrical { r, theta, z },
        Spherical { rho, theta, phi },
        Native(_),
    }
    struct Extend { edges, limit, method: _, output, native_options, source_settings }
    enum ExtendLimit {
        UpTo(f0),
        Distance(f0),
        Natural,
        Native(_),
    }
    enum FaceReference { Faces(f0), Adjacent { alternate } }
    struct Form { cage: _, native_options, source_settings }
    struct Healing { objective, tangency, tangency_objective, frozen }
    enum ImplicitSection {
        Line { mode, lengths },
        Circle(f0),
        Conic { guides, supports, parameter },
        Native(_),
    }
    struct ImplicitSweep {
        section,
        spine,
        limits,
        solution: _,
        corner: _,
        output,
        native_options,
        source_settings,
    }
    struct Knit {
        tolerance,
        simplify,
        elements,
        healing,
        federation,
        output,
        native_options,
        source_settings,
    }
    enum LineLength {
        Law(f0),
        UpTo(f0),
        Native(_),
    }
    enum LineMode {
        TwoGuides { first, second },
        Middle { guide, middle },
        Surface { guide, reference, from: _, angle },
        Curve { guide, curve, from: _, angle },
        Direction { guide, direction, from: _, angle },
        TangentTo { guide, surface },
        TwoTangents { first, second },
        Native(_),
    }
    struct MeshFeature { source, kind, native_options, source_settings }
    enum MeshKind {
        PlaneCut { plane, cut: _, fill: _ },
        Combine { tools, op: _ },
        Reduce { target },
        Remesh { edge_length, shape },
        Smooth { smoothness },
        Section { sketch },
        Repair,
        Remove,
        ReverseNormals,
        Convert { method: _ },
        Native(_),
    }
    struct Patch { planar, simplified, bounds, passing, output, native_options, source_settings }
    enum PatchBounds { Profile(f0), Loops { outer, inner } }
    struct PatchEdge { curve, condition }
    enum ReduceTarget { Deviation(f0), Proportion(f0), FaceCount(f0) }
    struct SplineCurve { closed, points, support }
    struct SplinePoint { tension, point, tangent }
    struct TextCurve { text, placement => "TextCurve.placement" }
    enum TextPlacement { Plane(f0), OnCurve { path }, OnFace { faces, path } }
    struct Unsew { edges, native_options, source_settings }
    struct UnsewFaces { faces, native_options, source_settings }
}
