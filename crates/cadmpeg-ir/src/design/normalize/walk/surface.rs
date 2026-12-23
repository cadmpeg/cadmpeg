// SPDX-License-Identifier: Apache-2.0
//! The walk over surfacing, wireframe, forms, and meshes (§6.6).

use cadmpeg_core::CodecError;

use crate::design::ops::surface::{
    BoundaryFill, BridgeEnd, CircleMode, CombineOperand, CurveDefinition, CurveFeature,
    CurveOffset, EquationCoordinates, Extend, ExtendLimit, FaceReference, Form, Healing,
    ImplicitSection, ImplicitSweep, Knit, LineLength, LineMode, MeshFeature, MeshKind, Patch,
    PatchBounds, PatchEdge, SplineCurve, SplinePoint, TextCurve, TextPlacement, Unsew, UnsewFaces,
};

use super::{Visit, Walk};

normalize_fields! {
    struct BoundaryFill {
        tools,
        cells,
        regions: _,
        cap_planar: _,
        merge: _,
        tools_after: _,
        boolean,
        native_options,
        source_settings,
    }
    struct BridgeEnd { curve, at, continuity: _, tension: _, reversed: _ }
    enum CircleMode {
        ThreeGuides { guides },
        TwoGuidesRadius { guides, radius },
        CenterAngles { center, reference, from: _, angles },
        CenterRadius { center, radius },
        TangentTwoGuides { passing, limit, surface },
        TangentGuideRadius { passing, surface, radius, trim: _ },
        TangentLimitRadius { limit, surface, radius, angles },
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
        Corner { arc, trim: _ },
        Polygon { placement, sides: _, circumradius: _ },
        Point(f0),
        Equation { frame, coordinates },
        Combined { first, second, nearest: _ },
        Offset { curve, support, offset, measure: _, corner: _, smoothing: _ },
        Smoothed {
            curve,
            max_deviation: _,
            tangency_threshold: _,
            curvature_ratio: _,
            continuity: _,
        },
        Native(_),
    }
    struct CurveFeature { definition, native_options, source_settings }
    enum CurveOffset {
        Law(f0),
        Through(f0),
    }
    enum EquationCoordinates {
        Cartesian { x, y, z },
        Cylindrical { r, theta, z },
        Spherical { rho, theta, phi },
        Native(_),
    }
    struct Extend { edges, limit, method: _, output, native_options, source_settings }
    enum ExtendLimit {
        UpTo(f0),
        Distance(_),
        Natural,
        Native(_),
    }
    enum FaceReference { Faces(f0), Adjacent { alternate: _ } }
    struct Form { cage: _, native_options, source_settings }
    struct Healing { objective: _, tangency: _, tangency_objective: _, frozen }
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
        elements,
        tolerance: _,
        simplify: _,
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
        Section { sketch: _ },
        Reduce { target: _ },
        Repair,
        Remesh { edge_length: _, shape: _ },
        Smooth { smoothness: _ },
        Remove,
        ReverseNormals,
        Convert { method: _ },
        Native(_),
    }
    struct Patch {
        bounds,
        passing,
        planar: _,
        simplified: _,
        output,
        native_options,
        source_settings,
    }
    enum PatchBounds {
        Profile(f0),
        Loops { outer, inner },
    }
    struct PatchEdge { curve, condition }
    struct SplineCurve { points, closed: _, support }
    struct SplinePoint { point, tangent, tension: _ }
    struct TextCurve { text: _, placement }
    enum TextPlacement { Plane(f0), OnCurve { path }, OnFace { faces, path } }
    struct Unsew { edges, native_options, source_settings }
    struct UnsewFaces { faces, native_options, source_settings }
}
