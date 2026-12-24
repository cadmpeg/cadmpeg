// SPDX-License-Identifier: Apache-2.0
//! [`WireWalk`] implementations for the operation family types.

use super::{WireFound, WireWalk};

use crate::design::ops::assembly::{
    AssemblyContext, ComponentPattern, MirrorComponents, Place, PlaceSet, RigidGroup,
};
use crate::design::ops::body::{
    BodyMate, Combine, DeleteBodies, DeleteFaces, Extract, Flex, Graft, InstanceChange,
    InstanceOverride, Kept, MoveFaces, Pattern, PatternInstances, PatternSeeds, ReplaceFaces,
    ReverseBodies, ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TemplateInput,
    TemplateInstance, TransformBodies, TransformStep, Transformation,
};
use crate::design::ops::dressup::{
    Along, BlendControls, BlendLimit, Chamfer, ChamferSet, ChamferSize, Corner, Decal,
    DecalPlacement, Dome, Draft, DraftAngle, DraftSet, EdgeSetback, Emboss, FaceSide,
    FaceThickness, Fillet, FilletSection, FilletSet, FilletSize, Hole, HolePositions, HoleShape,
    LimitAt, Offset, OffsetResult, OffsetSet, RoundSide, SeriesStage, Setbacks, ShellFeature,
    StageHole, StationAt, Stations, Thicken, Thread, ThreadLength, ThreadSpec, Transition,
    TransitionKind, ValueStation,
};
use crate::design::ops::shared::{
    ChainLayout, ChainLink, ChainLinks, CircularLayout, CompositeStage, InstanceOrientation, Joint,
    JointConnector, JointKind, Law, Limit, LinearLayout, LinearRun, Locus, MirrorLayout,
    PathReference, PathRollControl, PatternLayout, PatternRun, RunSides, ScaleLayout, Spacing,
    Span,
};
use crate::design::ops::sheet_metal::{
    AngleRange, BendAllowance, BendEquations, BendSet, ConnectBetween, Convert, ConvertBend,
    ConvertFrom, ConvertRip, Flange, FlangeHeight, FlangeWidth, Hem, Rip, RipPath, SheetMetal,
    SheetMetalKind, SheetMetalRule, StampForm, StampOutline, VertexBend,
};
use crate::design::ops::surface::{
    BoundaryFill, BridgeEnd, CircleMode, CombineOperand, CurveDefinition, CurveFeature,
    CurveOffset, EquationCoordinates, Extend, ExtendLimit, FaceReference, Form, Healing,
    ImplicitSection, ImplicitSweep, Knit, LineLength, LineMode, MeshFeature, MeshKind, Patch,
    PatchBounds, PatchEdge, SplineCurve, SplinePoint, TextCurve, TextPlacement, Unsew, UnsewFaces,
};
use crate::design::ops::swept::{
    Connector, Correspondence, Extrude, ExtrudeDirection, ExtrudeOrigin, Guide, HelicalSection,
    HelicalSweep, Helix, HelixShape, HelixStart, HelixTaper, Loft, PointCondition, PointSection,
    Primitive, ProfilePlacement, ProfilePosition, Revolve, Rib, RibGrowth, ScalingLaw, Seam,
    Section, SectionForm, Spine, SpineLimits, Sweep, SweepControls, SweepGuide, SweepOrientation,
    SweepSection, Twist,
};

wire_fields! {
    enum Along { Chain {}, Edge(v0) }
    struct AngleRange { value, to_inclusive: _, to: _, from_inclusive: _, from: _ }
    struct AssemblyContext { participants }
    enum BendAllowance { KFactor(_), KFactorTable(_), Table(_), Equations(v0) }
    struct BendEquations { yields: _, ranges, angle: _ }
    enum BendSet { All, Selected(v0) }
    struct BlendControls {
        transitions,
        round_corners: _,
        overflow: _,
        limits,
        keep_features: _,
        keep,
        corners,
        corner_style: _,
    }
    struct BlendLimit { reversed: _, at }
    struct BodyMate { kind, connectors, alignment: _ }
    struct BoundaryFill, recorded {
        tools_after: _,
        tools,
        source_settings,
        regions: _,
        native_options,
        merge: _,
        cells,
        cap_planar: _,
        boolean,
    }
    struct BridgeEnd { tension: _, reversed: _, curve, continuity: _, at }
    struct ChainLayout { path, links }
    struct ChainLink { pins }
    enum ChainLinks { Connected(v0), Native { picks, kind: _ } }
    struct Chamfer, recorded { source_settings, sets, native_options, controls }
    struct ChamferSet { size, reference, measure: _, flip: _, edges }
    enum ChamferSize {
        Distance(_),
        Distances { second: _, first: _ },
        DistanceAngle { distance: _, angle: _ },
        WidthAngle { width: _, angle: _ },
        HeightAngle { height: _, angle: _ },
        Vertex(v0),
        Native(_),
    }
    enum CircleMode {
        ThreeGuides { guides },
        TwoGuidesRadius { radius, guides },
        CenterAngles { reference, from: _, center, angles },
        CenterRadius { radius, center },
        TangentTwoGuides { surface, passing, limit },
        TangentGuideRadius { trim: _, surface, radius, passing },
        TangentLimitRadius { surface, radius, limit, angles },
        Native(_),
    }
    struct CircularLayout { radial, orientation, axis, angular }
    struct Combine, recorded {
        tools_after: _,
        tools,
        target,
        source_settings,
        op: _,
        new_component: _,
        native_options,
    }
    struct CombineOperand { direction, curve }
    struct ComponentPattern, recorded {
        source_settings,
        seeds,
        native_options,
        layout,
        instances: _,
    }
    enum CompositeStage { Linear(v0), Circular(v0), Mirror(v0), Scale(v0), Native(_) }
    enum ConnectBetween { Apart(v0), SharedEdge(v0) }
    struct Connector { points }
    struct Convert { thickness: _, rule: _, rips, keep_solid: _, from, fixed, body, bend: _ }
    enum ConvertBend { Edge { radius: _, edge }, Face { face } }
    enum ConvertFrom { Faces { side: _, bends }, ThinSolid }
    struct ConvertRip { path, gap: _ }
    struct Corner { vertex, setbacks }
    struct Correspondence { mode: _, connectors }
    enum CurveDefinition {
        Spline(v0),
        Helix(v0),
        Projection { source, onto, direction },
        Intersection { second, first },
        Bridge { ends },
        Text(v0),
        Constructed(v0),
        Corner { trim: _, arc },
        Polygon { sides: _, placement, circumradius: _ },
        Point(v0),
        Equation { frame, coordinates },
        Combined { second, nearest: _, first },
        Offset { support, smoothing: _, offset, measure: _, curve, corner: _ },
        Smoothed {
            tangency_threshold: _,
            max_deviation: _,
            curve,
            curvature_ratio: _,
            continuity: _,
        },
        Native(_),
    }
    struct CurveFeature, recorded { source_settings, native_options, definition }
    enum CurveOffset { Law(v0), Through(v0) }
    struct Decal, recorded {
        source_settings,
        placement,
        opacity: _,
        native_options,
        image: _,
        faces,
        chain_faces: _,
    }
    struct DecalPlacement { width: _, mirrored: _, height: _, frame }
    struct DeleteBodies, recorded { source_settings, retain: _, native_options, bodies }
    struct DeleteFaces, recorded { source_settings, native_options, heal: _, faces }
    struct Dome, recorded {
        source_settings,
        shape: _,
        points,
        native_options,
        height: _,
        faces,
        direction,
        concave: _,
    }
    struct Draft, recorded {
        steps: _,
        source_settings,
        sets,
        pull,
        parting,
        neutral,
        native_options,
    }
    enum DraftAngle { One(_), Two { second: _, first: _ }, Symmetric(_), Variable(v0), Native(_) }
    struct DraftSet { fixed, faces, angle }
    struct EdgeSetback { edge, distance: _ }
    struct Emboss, recorded {
        targets,
        source_settings,
        profile,
        native_options,
        mapping: _,
        face,
        effect: _,
        direction,
    }
    enum EquationCoordinates {
        Cartesian { z, y, x },
        Cylindrical { z, theta, r },
        Spherical { theta, rho, phi },
        Native(_),
    }
    struct Extend, recorded { source_settings, output, native_options, method: _, limit, edges }
    enum ExtendLimit { Distance(_), UpTo(v0), Natural, Native(_) }
    struct Extract, recorded { source_settings, source, reversed: _, native_options }
    struct Extrude, recorded {
        span,
        source_settings,
        sheet_cut: _,
        profile,
        outside: _,
        output,
        origin,
        native_options,
        loops: _,
        fit: _,
        draft: _,
        direction,
    }
    enum ExtrudeDirection {
        ProfileNormal { reversed: _ },
        Along { lengths_along_normal: _, direction },
    }
    enum ExtrudeOrigin {
        ProfilePlane,
        Offset(_),
        Plane(v0),
        Point(v0),
        Faces { offset: _, faces },
    }
    enum FaceReference { Faces(v0), Adjacent { alternate: _ } }
    struct FaceSide { hold, faces }
    struct FaceThickness { thickness: _, faces }
    struct Fillet, recorded { source_settings, sets, native_options, controls }
    struct FilletSection { weight: _, size, profile: _ }
    enum FilletSet {
        Edges { spine, section, hold, edges },
        Faces { trim: _, spine, section, second, near, first },
        FullRound { second, first, center },
    }
    enum FilletSize {
        Radius(_),
        Chord(_),
        Offsets { second: _, first: _ },
        Variable(v0),
        Held,
        ByProfile,
        Native(_),
    }
    struct Flange {
        width,
        rule: _,
        position: _,
        corner: _,
        outline,
        height_datum: _,
        height,
        edges,
        bend: _,
        angle: _,
    }
    enum FlangeHeight { Distance(_), UpTo { target, offset: _ } }
    enum FlangeWidth {
        Full,
        Centered { width: _ },
        FromEnds { second: _, first: _ },
        FromReference { width: _, reversed: _, offset: _, from },
        PerEdge(_),
        CenteredPerEdge(_),
    }
    struct Flex, recorded { trims: _, source_settings, native_options, kind: _, frame, bodies }
    struct Form, recorded { source_settings, native_options, cage: _ }
    struct Graft, recorded { source_settings, simplify: _, sheet, native_options, flip: _, body }
    struct Guide { tangency, path, influence: _ }
    struct Healing { tangency_objective: _, tangency: _, objective: _, frozen }
    enum HelicalSection { Profile(v0), Generated { shape: _, placement: _ } }
    struct HelicalSweep, recorded { source_settings, section, output, native_options, helix }
    struct Helix { start, shape, placement, hand: _ }
    enum HelixShape { Helix { taper, law: _ }, Spiral { law: _ }, Native(_) }
    enum HelixStart { Radius { radius: _, angle: _ }, Point(v0), Circle(v0) }
    enum HelixTaper { Angle(_), Growth(_), Radius(v0) }
    struct Hem { side: _, rule: _, position: _, form: _, edges }
    struct Hole, recorded {
        thread,
        targets,
        start,
        standard: _,
        source_settings,
        shape,
        series,
        positions,
        native_options,
        extent,
        direction,
    }
    enum HolePositions {
        Points { points, centers: _ },
        Placed(v0),
        PointsAndPlaced { points, centers: _, placed },
    }
    enum HoleShape { Bore(_), Revolved(v0), Slot { measure: _, length: _, direction, bore: _ } }
    enum ImplicitSection {
        Line { mode, lengths },
        Circle(v0),
        Conic { supports, parameter, guides },
        Native(_),
    }
    struct ImplicitSweep, recorded {
        spine,
        source_settings,
        solution: _,
        section,
        output,
        native_options,
        limits,
        corner: _,
    }
    enum InstanceChange { Skipped, Varied { parameters } }
    enum InstanceOrientation {
        Fixed,
        Follow,
        Frenet,
        Rolled { seed_axis, reference_axis: _, reference },
        Native(_),
    }
    struct InstanceOverride { index: _, change }
    struct Joint, recorded { source_settings, native_options, kind, connectors, alignment: _ }
    enum JointConnector { Frame(v0), Plane(v0), Axis(v0), Direction(v0), Point(v0), Entity(v0) }
    enum JointKind {
        Motion { offset: _, motion: _, limits: _, drives: _, axes },
        Coincident { offset: _ },
        Concentric,
        Insert { offset: _ },
        Distance { limits: _, distance: _ },
        Angle { limits: _, angle: _ },
        Parallel,
        Perpendicular,
        Tangent { contact: _ },
        PointOnAxis { distance: _ },
        Symmetric { plane },
        Width { pair, mode: _ },
        Slot { position: _, lock_rotation: _ },
        Path { roll, position: _, pitch_yaw: _ },
        Coupling { joints, coupling: _ },
        Native(_),
    }
    enum Kept<S> where S { All { form: _ }, Side { side: _ }, Pieces { remove, keep }, Native(_) }
    struct Knit, recorded {
        tolerance: _,
        source_settings,
        simplify: _,
        output,
        native_options,
        healing,
        federation,
        elements,
    }
    enum Law<Q> where Q {
        Constant(_),
        Linear { start: _, end: _ },
        Curve(v0),
        Expression(v0),
        Native(_),
    }
    enum Limit<Q> where Q {
        AtOrigin,
        Amount(_),
        ThroughAll,
        Next,
        Last,
        Unread,
        ToGeometry { target, offset: _, far: _, extend: _ },
        ToPlane(v0),
        ToPoint(v0),
        Native(_),
    }
    enum LimitAt { Element(v0), Point(v0) }
    enum LineLength { Law(v0), UpTo(v0), Native(_) }
    enum LineMode {
        TwoGuides { second, first },
        Middle { middle, guide },
        Surface { reference, guide, from: _, angle },
        Curve { guide, from: _, curve, angle },
        Direction { guide, from: _, direction, angle },
        TangentTo { surface, guide },
        TwoTangents { second, first },
        Native(_),
    }
    struct LinearLayout { seed_only: _, second, first }
    struct LinearRun { run, direction }
    enum Locus { Centroid, Point(v0) }
    struct Loft, recorded {
        start,
        spine,
        source_settings,
        shape: _,
        sections,
        output,
        native_options,
        guides,
        end,
        cross,
        correspondence,
    }
    struct MeshFeature, recorded { source_settings, source, native_options, kind }
    enum MeshKind {
        Section { sketch: _ },
        PlaneCut { plane, fill: _, cut: _ },
        Reduce { target: _ },
        Repair,
        Remesh { shape: _, edge_length: _ },
        Smooth { smoothness: _ },
        Combine { tools, op: _ },
        Remove,
        ReverseNormals,
        Convert { method: _ },
        Native(_),
    }
    struct MirrorComponents, recorded { source_settings, seeds, results: _, plane, native_options }
    struct MirrorLayout { stitch_tolerance: _, plane }
    struct MoveFaces, recorded { transformation, source_settings, native_options, faces }
    struct Offset, recorded {
        source_settings,
        sets,
        result,
        native_options,
        join: _,
        face_meeting: _,
    }
    enum OffsetResult { Move {}, Copy(v0) }
    struct OffsetSet { faces, distance: _ }
    struct Patch, recorded {
        source_settings,
        simplified: _,
        planar: _,
        passing,
        output,
        native_options,
        bounds,
    }
    enum PatchBounds { Profile(v0), Loops { outer, inner } }
    struct PatchEdge { curve, condition }
    enum PathReference { PlaneNormal, Direction(v0) }
    enum PathRollControl { Free, UpVector { vector, flip: _, axis: _ } }
    struct Pattern, recorded { source_settings, seeds, native_options, layout, instances }
    enum PatternInstances { Implicit(v0), Members(_) }
    enum PatternLayout {
        Linear(v0),
        Circular(v0),
        Path { run, path, orientation },
        Points { reference, points },
        Dimensions(_),
        Table(_),
        Mirror(v0),
        Composite(v0),
        Scale(v0),
        Follow(v0),
        Chain(v0),
        Native(_),
    }
    struct PatternRun<Q> where Q { spacing, sides, seed: _, increments: _ }
    enum PatternSeeds { Features { method: _, features }, Faces(v0), Bodies { join: _, bodies } }
    struct Place, recorded {
        source_settings,
        scale,
        placement,
        packaged: _,
        occurrence: _,
        native_options,
        constraints,
        base: _,
    }
    struct PlaceSet, recorded { source_settings, occurrences: _, native_options }
    enum PointCondition { Sharp, Tangent { weight: _ }, TangentToPlane { weight: _, plane } }
    struct PointSection { point, condition }
    struct Primitive, recorded { source_settings, shape: _, placement, output, native_options }
    enum ProfilePlacement { InPlace, Positioned(v0) }
    struct ProfilePosition { swap_axes: _, origin, direction, angle: _ }
    struct ReplaceFaces, recorded { source_settings, replacement, native_options, faces }
    struct ReverseBodies, recorded { source_settings, native_options, bodies }
    struct Revolve, recorded {
        span,
        source_settings,
        profile,
        output,
        native_options,
        loops: _,
        fit: _,
        axis,
    }
    struct Rib, recorded {
        thickness_at: _,
        thickness: _,
        source_settings,
        root_fillet: _,
        profile,
        native_options,
        growth,
        flipped: _,
        extent,
        extend_profile: _,
        draft: _,
        boolean,
    }
    enum RibGrowth { InPlane, Normal, Along(v0), Native(_) }
    struct RigidGroup, recorded { source_settings, native_options, members: _ }
    enum Rip { Faces { faces }, Along { width: _, path } }
    enum RipPath {
        Ruling { face, at },
        Line { to, from, face },
        Edges(v0),
        Sketched { through: _, profile },
    }
    enum RoundSide { Automatic {}, Faces(v0) }
    enum RunSides<Q> where Q { One, Against, Symmetric { extent: _, count: _ }, Reverse(v0) }
    enum ScaleFactors { Uniform(_), PerAxis { frame, factors: _ } }
    struct ScaleLayout { factor: _, count: _, center }
    enum ScalingLaw { Taper(_), Law(v0), Area, Perimeter, Point(v0), Curve(v0), Native(_) }
    enum Seam { Vertex(v0), Parameter(_) }
    struct Section { trim_support: _, spine_point, seam, form, flip: _, condition }
    enum SectionForm { Profile(v0), Placed { profile, placement } }
    struct SeriesStage { parts, hole }
    enum Setbacks { Uniform(_), PerEdge(v0) }
    struct SheetMetal, recorded { source_settings, native_options, allowance, kind }
    enum SheetMetalKind {
        AttachedPlate { profile, thickness: _, side: _, attachment },
        AttachedBend {
            plate: _,
            attachment,
            inside_radius: _,
            relief: _,
            transition_form: _,
            transition_radius: _,
        },
        UnchangedCorner { bend: _ },
        ApplyRule { rule: _, bodies },
        Wall { thickness: _, side: _, rule: _, profile },
        ContourFlange {
            width,
            vertex_bends,
            thickness: _,
            rule: _,
            profile,
            extent,
            edges,
            bend: _,
        },
        Flange(v0),
        Hem(v0),
        Bend {
            zone: _,
            radius_side: _,
            radius: _,
            line_face: _,
            line,
            flat_length: _,
            fixed_side: _,
            angle: _,
        },
        Connect { radius: _, extension: _, double: _, between },
        Rip(v0),
        Convert(v0),
        BreakCorner { size: _, shape: _, corners },
        CornerSeam { seam: _, rule: _, relief: _, corners },
        CornerRelief { relief: _, corners },
        ExtendWall { to, edge },
        ExtrudedHole { rule: _, root_fillet: _, height: _, entry, bore },
        Stamp { rule: _, form, entry },
        ToolForm { tool: _, rule: _, placement, constraints },
        Unfold { fixed, bends },
        Refold { bends },
        FlatPattern { fixed },
        Native(_),
    }
    struct SheetMetalRule, by_id, recorded {
        thickness: _,
        source_settings,
        scope: _,
        native_ref: _,
        native_options,
        name: _,
        id: _,
        bend: _,
        allowance,
    }
    struct ShellFeature, recorded {
        thickness: _,
        source_settings,
        removed,
        native_options,
        join: _,
        faces,
        face_meeting: _,
        bodies,
    }
    enum Spacing<Q> where Q {
        Pitch { pitch: _, count: _ },
        Span { span: _, count: _ },
        PitchSpan { span: _, pitch: _ },
        Fit { count: _ },
        UpTo { reference, offset: _, from, fill: _ },
        List(_),
        Native(_),
    }
    enum Span<Q> where Q { Between { start, end }, Symmetric { measure: _, amount: _, limit } }
    enum Spine { Path { path, controls }, Centerline { stations: _, sections: _, path }, Computed }
    struct SpineLimits { start, end }
    struct SplineCurve { support, points, closed: _ }
    struct SplinePoint { tension: _, tangent, point }
    struct Split, recorded { source_settings, native_options, mode }
    enum SplitMethod { Intersect, Project(v0) }
    enum SplitMode { ByTools { tools, targets, method, kept }, Mutual { kept, elements } }
    enum SplitTool { Plane(v0), Geometry { tools, extend: _ }, Silhouette(v0) }
    enum StageHole { Stated { thread, standard: _, shape, extent }, PartFeature(_) }
    enum StampForm {
        Raised { wall_angle: _, rim_radius: _, outline, height: _, floor_radius: _ },
        Bridge {
            width: _,
            wall_angle: _,
            rim_radius: _,
            relief_length: _,
            placement,
            length: _,
            height: _,
            floor_radius: _,
        },
        Louver { wall_angle: _, rim_radius: _, profile, open_edge, flap_angle: _, depth: _ },
        Bead { section_radius: _, path, height: _, end_radius: _ },
        StiffeningRib { wall_angle: _, rim_radius: _, length: _, bottom_radius: _, bend, at },
    }
    enum StampOutline { Profile(v0), Circle { diameter: _, center } }
    enum StationAt { Parameter { fraction: _, along }, Point(v0), Native(_) }
    struct Stations<Q> where Q { points, law: _, chain_start }
    struct Sweep, recorded {
        transition: _,
        source_settings,
        section,
        placement,
        path,
        output,
        native_options,
        limits,
        guides,
        extent: _,
        controls,
    }
    struct SweepControls { twist, scaling, orientation }
    struct SweepGuide { path, extent: _ }
    enum SweepOrientation {
        FollowPath,
        MinimumTwist,
        Frenet,
        Fixed,
        Guides(_),
        Direction(v0),
        Surface(v0),
        Point(v0),
        Curve { tangent: _, path, curvilinear: _ },
        Native(_),
    }
    enum SweepSection { Profile(v0), Generated { turn: _, shape: _ } }
    struct TemplateInput { role: _, reference }
    struct TemplateInstance, recorded {
        template: _,
        source_settings,
        parameters: _,
        native_options,
        members: _,
        inputs,
    }
    struct TextCurve { text: _, placement }
    enum TextPlacement { Plane(v0), OnCurve { path }, OnFace { path, faces } }
    struct Thicken, recorded { thickness: _, source_settings, native_options, faces, boolean }
    struct Thread, recorded { start, spec, source_settings, native_options, face }
    enum ThreadLength { Full, Blind(_), ToElement { offset: _, element }, Standard, Native(_) }
    struct ThreadSpec {
        standard: _,
        pitch_diameter: _,
        pitch: _,
        modeled: _,
        minor_diameter: _,
        major_diameter: _,
        length,
        hand: _,
    }
    struct TransformBodies, recorded {
        transformation,
        source_settings,
        native_options,
        mode: _,
        bodies,
    }
    enum TransformStep {
        Translate { distance: _, direction },
        Components { frame, delta: _ },
        PointToPoint { to, from },
        Rotate { axis, angle: _ },
        FrameToFrame { to, from },
        Scale { factors, center },
        Fixed(_),
        Constrained { mates },
        Native(_),
    }
    struct Transformation { steps, resolved: _ }
    struct Transition { native_options, kind, between: _, at }
    enum TransitionKind {
        Continue,
        Intersect,
        Stop,
        StopAt(v0),
        CornerSphere { radius: _, lengths: _ },
        RollingBall { radius: _, against },
        SweptAround { radius: _, against },
        Blend,
        Native(_),
    }
    enum Twist { Angle(_), Law(v0) }
    struct Unsew, recorded { source_settings, native_options, edges }
    struct UnsewFaces, recorded { source_settings, native_options, faces }
    struct ValueStation<Q> where Q { value: _, at }
    struct VertexBend { vertex, radius_side: _, radius: _ }
}
